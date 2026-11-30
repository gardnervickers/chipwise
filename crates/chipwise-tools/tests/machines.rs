use std::{fs, path::PathBuf};

use chipwise_feeds::models::MachineProfile;
use chipwise_tools::{
    Coolant, Geometry, Holder, HolderRef, HolderSegment, Library, Severity, Tool, ToolChangerKind,
    ToolKind, bundled_machines, find_machine, load_machine, load_machines, tool_fits_machine,
    tool_fits_machine_with_holder, validate_machine,
};

#[test]
fn machine_profiles_can_declare_rigid_tapping() {
    let base = include_str!("../../../mymill_feeds/profiles/machines/generic-mill.yaml");
    assert!(
        !chipwise_tools::Machine::from_yaml(base)
            .unwrap()
            .rigid_tapping
    );
    let profile = format!("{base}\nrigid_tapping: true\n");
    let machine = chipwise_tools::Machine::from_yaml(&profile).unwrap();
    assert!(machine.rigid_tapping);
}

fn profiles_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mymill_feeds/profiles/machines")
}

#[test]
fn bundled_profiles_load_in_both_rust_models() {
    let directory = profiles_dir();
    let profiles = load_machines(&directory).unwrap();
    assert_eq!(profiles, bundled_machines().unwrap());
    for name in [
        "pm728vt",
        "tormach_770",
        "generic-mill",
        "generic-tcp-trunnion",
        "compact-er11-router",
        "bt30-carousel-vmc",
    ] {
        let path = directory.join(format!("{name}.yaml"));
        let machine = find_machine(name, &directory).unwrap();
        assert_eq!(
            machine,
            find_machine(path.to_str().unwrap(), &directory).unwrap()
        );
        assert_eq!(machine, load_machine(&path).unwrap());
        assert!(profiles.contains(&machine));
        assert!(validate_machine(&machine).is_empty(), "{machine:?}");

        let raw_yaml = fs::read_to_string(path).unwrap();
        let native_input = serde_yaml::from_str::<serde_json::Value>(&raw_yaml).unwrap();
        let native: MachineProfile = serde_json::from_value(native_input).unwrap();
        assert_eq!(native.name, machine.name);
        assert_eq!(native.max_rpm, machine.max_rpm);
        assert_eq!(native.power_scale, machine.power_scale);
    }

    let mill = find_machine("generic-mill", &directory).unwrap();
    assert_eq!(
        mill,
        find_machine("generic-vmc-linuxcnc", &directory).unwrap()
    );
    assert_eq!(mill.min_rpm, 300.0);
    assert_eq!(mill.max_rpm, 24_000.0);
    assert_eq!(mill.peak_torque_rpm, 6_000.0);
    assert_eq!(mill.max_feed_mm_min, 5_000.0);
    assert_eq!(mill.spindle_power_kw, 2.2);
    assert_eq!(
        mill.travel.map(|travel| (travel.x, travel.y, travel.z)),
        Some((600.0, 400.0, 400.0))
    );
    assert_eq!(mill.coolant, [Coolant::Flood, Coolant::Mist, Coolant::Air]);
    assert_eq!(mill.controller.as_deref(), Some("linuxcnc"));
    assert_eq!(mill.work_offsets.first().map(String::as_str), Some("G54"));

    let router = find_machine("compact-er11-router", &directory).unwrap();
    assert_eq!(router.spindle_taper.as_deref(), Some("ER11"));
    let vmc = find_machine("bt30-carousel-vmc", &directory).unwrap();
    assert_eq!(vmc.spindle_taper.as_deref(), Some("BT30"));
    let changer = vmc.tool_changer.unwrap();
    assert_eq!(changer.kind, ToolChangerKind::Carousel);
    assert_eq!(changer.capacity, Some(20));
}

#[test]
fn generic_mill_defaults_to_a_twelve_pocket_carousel() {
    let mill = find_machine("generic-mill", &profiles_dir()).unwrap();
    let changer = mill.tool_changer.unwrap();
    assert_eq!(changer.kind, ToolChangerKind::Carousel);
    assert_eq!(changer.capacity, Some(12));
    assert_eq!(changer.tool_change_time_s, Some(8.));
}

#[test]
fn machine_validation_identifies_the_invalid_limits() {
    let mut machine = find_machine("generic-mill", &profiles_dir()).unwrap();
    machine.max_rpm = machine.min_rpm;
    machine.travel.as_mut().unwrap().z = 0.0;
    machine.max_feed_mm_min = f64::NAN;
    machine.max_rapid_mm_min = Some(-50.0);
    machine.tool_changer.as_mut().unwrap().capacity = Some(0);
    machine.tool_changer.as_mut().unwrap().tool_change_time_s = Some(0.0);
    machine.max_tool_diameter = Some(0.0);
    let issues = validate_machine(&machine);
    for field in [
        "max_rpm",
        "travel.z",
        "max_feed_mm_min",
        "max_rapid_mm_min",
        "tool_changer.capacity",
        "tool_changer.tool_change_time_s",
        "max_tool_diameter",
    ] {
        assert!(
            issues.iter().any(|issue| {
                issue.field == field
                    && issue.severity == Severity::Error
                    && !issue.message.is_empty()
                    && !issue.fix_hint.is_empty()
            }),
            "missing machine validation issue for {field}"
        );
    }
}

fn test_tool() -> (Tool, Holder) {
    let tool = Tool {
        id: "em6".into(),
        name: "6 mm flat end mill".into(),
        kind: ToolKind::FlatEndmill,
        material: "carbide".into(),
        geometry: Geometry {
            diameter: Some(6.0),
            shank_diameter: Some(6.0),
            overall_length: Some(45.0),
            ..Geometry::default()
        },
        stickout: Some(23.0),
        max_rpm: Some(9_000.0),
        ..Tool::default()
    };
    let holder = Holder {
        id: "bt30".into(),
        name: "BT30 holder".into(),
        spindle_taper: Some("bt-30".into()),
        gauge_length: Some(40.0),
        segments: vec![HolderSegment {
            lower_diameter: 30.0,
            upper_diameter: 46.0,
            height: 40.0,
        }],
    };
    (tool, holder)
}

#[test]
fn machine_fit_checks_both_inline_and_shared_holders() {
    let machine = find_machine("bt30-carousel-vmc", &profiles_dir()).unwrap();
    let (mut tool, holder) = test_tool();
    tool.holder = Some(HolderRef::Inline(holder.clone()));
    assert!(tool_fits_machine(&tool, &machine).is_empty());
    assert_eq!(machine.rpm_window(&tool), Some((100.0, 9_000.0)));

    let mut library = Library::new("Shared holders");
    tool.holder = Some(HolderRef::Id(holder.id.clone()));
    library.holders.push(holder);
    assert!(tool_fits_machine_with_holder(&tool, library.holder_for(&tool), &machine).is_empty());

    let machine = find_machine("compact-er11-router", &profiles_dir()).unwrap();
    tool.gauge_length = Some(80.0);
    tool.max_rpm = Some(6_000.0);
    let issues = tool_fits_machine_with_holder(&tool, library.holder_for(&tool), &machine);
    assert_eq!(machine.rpm_window(&tool), None);
    assert_eq!(
        issues
            .iter()
            .map(|issue| issue.field.as_str())
            .collect::<Vec<_>>(),
        [
            "holder.spindle_taper",
            "max_tool_length",
            "max_tool_diameter",
            "max_rpm"
        ]
    );
    assert!(issues.iter().all(|issue| {
        issue.severity == Severity::Error && issue.tool_id.as_deref() == Some(tool.id.as_str())
    }));
}

#[test]
fn machine_fit_keeps_estimated_length_provisional() {
    let mut machine = find_machine("bt30-carousel-vmc", &profiles_dir()).unwrap();
    machine.max_tool_length = Some(60.0);
    let (mut tool, holder) = test_tool();
    tool.holder = Some(HolderRef::Inline(holder));
    let measured = tool_fits_machine(&tool, &machine);
    assert_eq!(measured.len(), 1);
    assert_eq!(measured[0].field, "max_tool_length");
    assert_eq!(measured[0].severity, Severity::Error);

    tool.stickout_is_estimate = true;
    let estimated = tool_fits_machine(&tool, &machine);
    assert_eq!(estimated.len(), 1);
    assert_eq!(estimated[0].field, "max_tool_length");
    assert_eq!(estimated[0].severity, Severity::Warning);

    tool.gauge_length = Some(55.0);
    assert!(tool_fits_machine(&tool, &machine).is_empty());
}

#[test]
fn machine_fit_uses_mounted_lengths() {
    let mut machine = find_machine("bt30-carousel-vmc", &profiles_dir()).unwrap();
    machine.max_tool_length = Some(60.0);
    let (mut tool, mut holder) = test_tool();
    holder.gauge_length = None;
    tool.holder = Some(HolderRef::Inline(holder));
    tool.geometry.overall_length = Some(85.0);

    let unknown_gauge = tool_fits_machine(&tool, &machine);
    assert_eq!(unknown_gauge.len(), 1);
    assert_eq!(unknown_gauge[0].field, "max_tool_length");
    assert_eq!(unknown_gauge[0].severity, Severity::Warning);

    tool.stickout = Some(70.0);
    tool.gauge_length = Some(55.0);
    let overlong = tool_fits_machine(&tool, &machine);
    assert_eq!(overlong.len(), 1);
    assert_eq!(overlong[0].field, "max_tool_length");
    assert_eq!(overlong[0].severity, Severity::Error);
    assert!(overlong[0].message.contains("measured stickout"));
}
