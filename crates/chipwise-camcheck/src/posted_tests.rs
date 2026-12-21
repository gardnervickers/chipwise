//! Coupon and determinism coverage for the posted replay adapter.

#[path = "posted_tests/barrel.rs"]
mod barrel;

use std::collections::BTreeMap;

use chipwise_geom::{Curve3, Point3, Rigid, Unit3, Vec3};
use chipwise_kinematics::{LoweredItem, MachineModel, Setup, lower, profiles};
use chipwise_post::tcp;
use chipwise_toolpath::{
    CubicSpline, Feed, InterpRule, Move, MoveKind, OpId, PoseSample, RepositionReason, Span,
    Toolpath,
};

use super::{PostedCase, post_case, post_with_machine};
use crate::{
    Case, L4Options, Operation, RunOptions, cases, check_case_with_l4,
    coupon::blade::{BLADE_CASE_ID, reference_operation},
    run_case_with_l4,
    sweep::{Level, motion},
};

fn selected_machine<'a>(machine: &'a str, setup: Option<&'a str>) -> L4Options<'a> {
    L4Options {
        setup,
        ..L4Options::new(machine)
    }
}

#[test]
fn posted_axis_gate_detects_a_missing_initial_rotary_command() {
    let mut case = cases()
        .into_iter()
        .find(|case| case.id.contains("pocket"))
        .unwrap();
    case.operations.truncate(1);
    case.operations[0].path.spans = vec![Span::ConstantAxis {
        axis: Unit3::new(Vec3::new(0.0, 0.5, 0.75_f64.sqrt())).unwrap(),
        moves: vec![Move {
            curve: Curve3::Line {
                from: Point3::new(0.0, 0.0, 30.0),
                to: Point3::new(1.0, 0.0, 30.0),
            },
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(600.0),
            tag: Default::default(),
        }],
    }];
    let mut profile = profiles::named("xyzac-table-table")
        .unwrap()
        .machine()
        .clone();
    profile.additional_fields.remove("bodies");
    profile
        .additional_fields
        .remove("body_collision_exclusions");
    let mut posted = post_with_machine(
        &case,
        MachineModel::from_machine(&profile).unwrap(),
        "iso-tcp",
        &tcp::Options::default(),
        Rigid::identity(),
    )
    .unwrap();

    // The cut starts at a 30-degree tilt with no declared starting joints.
    // The NC must move the rotary from home to that tilt.
    assert!(posted.setup.start_joints.is_none());
    let [position_line] = posted.program.rotary_position_lines.as_slice() else {
        panic!("expected one initial rotary positioning block");
    };
    let decoded = posted.decode(0.25).unwrap();
    assert!(decoded.fidelity_gates.iter().all(|gate| gate.pass));

    let mut lines: Vec<_> = posted.program.text.lines().collect();
    lines[*position_line - 1] = "(initial rotary positioning omitted)";
    posted.program.text = lines.join("\n") + "\n";

    let decoded = posted.decode(0.25).unwrap();
    let axis = decoded
        .fidelity_gates
        .iter()
        .find(|gate| gate.name == "l5/axis_angle")
        .unwrap();
    assert!(!axis.pass, "{axis:?}");
    assert!(
        (axis.value.unwrap().to_degrees() - 30.0).abs() < 1e-4,
        "{axis:?}"
    );

    // The same NC is valid if the setup explicitly starts at the cut's index.
    posted.setup.start_joints = Some(posted.lowered.moves().next().unwrap().from);
    let decoded = posted.decode(0.25).unwrap();
    assert!(decoded.fidelity_gates.iter().all(|gate| gate.pass));
}

#[test]
fn posted_blend_replay_carries_the_deviation_into_clearance_and_fidelity() {
    let mut case = cases()
        .into_iter()
        .find(|case| case.id.contains("pocket"))
        .unwrap();
    case.operations.truncate(1);
    case.operations[0].path.spans = vec![Span::ConstantAxis {
        axis: Unit3::Z,
        moves: (0..8)
            .map(|i| {
                let point = |j| Point3::new(f64::from(j), 0.1 * f64::from(j % 2), 30.0);
                Move {
                    curve: Curve3::Line {
                        from: point(i),
                        to: point(i + 1),
                    },
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(600.0),
                    tag: Default::default(),
                }
            })
            .collect(),
    }];
    let mut profile = profiles::named("xyz").unwrap().machine().clone();
    profile.additional_fields.remove("bodies");
    profile
        .additional_fields
        .remove("body_collision_exclusions");
    let machine = MachineModel::from_machine(&profile).unwrap();
    let posted = post_with_machine(
        &case,
        machine,
        "linuxcnc-tcp",
        &tcp::Options {
            path_mode: Some(chipwise_post::PathMode::Blend),
            ..Default::default()
        },
        Rigid::identity(),
    )
    .unwrap();
    let bound = posted.program.checks.max_blend_deviation_mm;
    assert!(bound > 0.0);
    let replay = posted.replay(&case, 0.5).unwrap();
    assert!(
        replay
            .sweep
            .motion
            .origins
            .iter()
            .any(|origin| origin.chord_bound_mm == bound)
    );
    let fidelity = replay
        .fidelity_gates
        .iter()
        .find(|gate| gate.name == "l5/tip")
        .unwrap();
    assert!(
        fidelity.pass && fidelity.value.unwrap() >= bound,
        "{fidelity:?}"
    );
}

#[test]
fn clear_samples_keep_identical_tcp_paths_without_machine_bodies() {
    let all = cases();
    for id in [
        "coupon/pocket-box/flat6",
        "coupon/sphere-cap/ball6",
        "coupon/scallop-sphere/ball2",
    ] {
        let case = all.iter().find(|case| case.id == id).unwrap();
        let planned = super::lower_case(case, "xyz", chipwise_geom::Rigid::identity()).unwrap();
        let mut profile = serde_json::to_value(planned.machine.machine()).unwrap();
        profile.as_object_mut().unwrap().remove("bodies");
        profile
            .as_object_mut()
            .unwrap()
            .remove("body_collision_exclusions");
        let no_bodies = MachineModel::from_json(&profile.to_string()).unwrap();
        assert!(no_bodies.bodies().is_empty());
        let paths = case
            .operations
            .iter()
            .map(|op| op.path.clone())
            .collect::<Vec<_>>();
        let previous = lower(&paths, &no_bodies, &planned.setup, &planned.options, None).unwrap();
        assert_eq!(planned.lowered, previous, "{}", case.id);
    }
}

#[test]
fn posted_replay_reports_housing_collision_with_the_nc_line_and_body_names() {
    let case = cases()
        .into_iter()
        .find(|case| case.id.contains("pocket"))
        .unwrap();
    let mut posted = post_case(&case, L4Options::new("xyz")).unwrap();
    let first = posted.lowered.moves().next().unwrap();
    let gauge = posted.lowered.tools[first.tool].gauge_length.unwrap();
    let center = [first.from[0], first.from[1], first.from[2] + gauge];
    let nc = posted.program.text.clone();
    let first_nc_line = posted.program.decoded_moves[0].line;

    // Install different collision geometry after generating the checked NC.
    // The decoder must find the collision without a finding from lowering.
    let mut profile = serde_json::to_value(posted.machine.machine()).unwrap();
    profile["table_linear"] = serde_json::json!([]);
    profile["body_collision_exclusions"] = serde_json::json!([]);
    profile["bodies"] = serde_json::json!([
        {"name":"head housing", "mount":"Z", "shape":"box", "center":[0,0,0], "size":[4,4,4]},
        {"name":"trunnion", "mount":"fixed", "shape":"box", "center":center, "size":[4,4,4]}
    ]);
    posted.machine = MachineModel::from_json(&profile.to_string()).unwrap();
    let replay = posted.replay(&case, 0.5).unwrap();
    let metrics = replay.measure(&case, 0.5).unwrap();
    let hit = metrics
        .collisions
        .iter()
        .find(|hit| {
            hit.kind == crate::metrics::CollisionKind::MachineBody && hit.line == first_nc_line
        })
        .expect("posted body collision attributed to the first motion block");
    assert_eq!(hit.component, "head housing");
    assert_eq!(hit.fixture.as_deref(), Some("trunnion"));
    assert!(!hit.unresolved);
    assert!(
        crate::gate::standard_gates(&case, &metrics)
            .iter()
            .any(|gate| gate.name == "collisions" && !gate.pass)
    );
    assert_eq!(posted.program.text, nc);
}

#[test]
fn posted_replay_checks_native_spline_off_its_endpoint_chord() {
    let mut case = cases()
        .into_iter()
        .find(|case| case.id.contains("pocket"))
        .unwrap();
    case.operations.truncate(1);
    let curve = CubicSpline::new([
        Point3::new(0.0, 0.0, 30.0),
        Point3::new(10.0 / 3.0, 4.0, 30.0),
        Point3::new(20.0 / 3.0, 4.0, 30.0),
        Point3::new(10.0, 0.0, 30.0),
    ])
    .unwrap();
    case.operations[0].path.spans = vec![Span::Spline {
        axis: Unit3::Z,
        curve,
        kind: MoveKind::Link,
        feed: Feed::PerMinute(300.0),
        tag: Default::default(),
    }];
    let mut posted = post_case(
        &case,
        L4Options {
            dialect: "linuxcnc-tcp",
            native_splines: true,
            ..L4Options::new("xyz")
        },
    )
    .unwrap();
    let physical_line = posted
        .program
        .decoded_moves
        .iter()
        .find(|entry| entry.spline)
        .expect("expected a native spline in the NC program")
        .line;

    // Install the stop after posting. Only the curve near its quarter point
    // moves the table into the stop. The midpoint and endpoint chord are clear.
    let mut profile = serde_json::to_value(posted.machine.machine()).unwrap();
    profile["body_collision_exclusions"] = serde_json::json!([]);
    profile["bodies"] = serde_json::json!([
        {"name": "table", "mount": "Y", "shape": "box", "center": [0, 0, -40], "size": [0.5, 0.5, 0.5]},
        {"name": "stop", "mount": "fixed", "shape": "box", "center": [-2.5, -2.25, -40], "size": [0.5, 0.5, 0.5]}
    ]);
    posted.machine = MachineModel::from_json(&profile.to_string()).unwrap();
    let replay = posted.replay(&case, 0.5).unwrap();
    let hit = replay.sweep.machine_collision.unwrap();
    assert_eq!(replay.physical_lines[hit.line - 1], physical_line);
    assert_eq!((hit.first.as_str(), hit.second.as_str()), ("table", "stop"));
    assert!(!hit.unresolved);
}

#[test]
fn l4_coupons_pass_existing_gates_mutations_and_l5_on_each_machine_family() {
    let all = cases();
    let get = |name: &str| all.iter().find(|case| case.id.contains(name)).unwrap();
    let pocket = get("pocket");
    let sphere = get("sphere");
    let groove = get("groove");
    let tight = pocket_with_rewind(pocket);
    for (case, profile, mounting, dialect) in [
        (pocket, "xyz", None, "iso-tcp"),
        (sphere, "xyz", None, "iso-tcp"),
        (pocket, "xyzac-table-table", Some("side-90-x"), "iso-tcp"),
        (sphere, "xyzac-table-table", Some("oblique-30"), "iso-tcp"),
        (groove, "xyza-table-tcp", None, "iso-tcp"),
        // The generic fourth axis has no TCP: the same groove with pivot math.
        (groove, "xyza-table", None, "linuxcnc-pivot"),
        (
            pocket,
            "xyzbc-head-table",
            Some("side-90-x"),
            "linuxcnc-tcp",
        ),
        (sphere, "xyzbc-head-head", Some("oblique-30"), "iso-tcp"),
        (&tight, "xyzac-tight", None, "iso-tcp"),
    ] {
        let mut options = selected_machine(profile, mounting);
        options.dialect = dialect;
        let posted =
            post_case(case, options).unwrap_or_else(|err| panic!("{profile}/{}: {err}", case.id));
        let checks = &posted.program.checks;
        assert!(checks.max_tip_error_mm <= checks.rounding_mm + checks.linearization_mm);
        assert!(checks.max_rotary_error_deg <= 0.000_051);
        if mounting.is_some() {
            assert!(posted.lowered.items.iter().any(
                |item| matches!(item, LoweredItem::Reposition(reposition)
                if reposition.reason == RepositionReason::Start
                    && reposition.expanded.iter().any(|m| m.from[3..] != m.to[3..]))
            ));
        }
        let report = check_case_with_l4(case, &RunOptions::default(), options)
            .unwrap_or_else(|err| panic!("{profile}/{}: {err}", case.id));
        assert!(
            report.passed,
            "{profile}/{}: {:#?} {:#?}",
            case.id,
            report.gates.iter().filter(|g| !g.pass).collect::<Vec<_>>(),
            report
                .mutations
                .iter()
                .filter(|m| !m.passed)
                .collect::<Vec<_>>()
        );
        assert_eq!(report.mutations.len(), case.mutations.len());
        assert_eq!(
            report
                .gates
                .iter()
                .filter(|g| g.name.starts_with("l5/") && g.pass)
                .count(),
            6
        );
        let metrics = report.metrics.unwrap();
        assert!(metrics.joint_limit_margin.is_some());
        assert_eq!(metrics.joint_velocity_warnings, Some(0));
        let ratio = metrics.cycle_time_s / metrics.nominal_cycle_time_s.unwrap();
        assert!((metrics.cycle_time_ratio.unwrap() - ratio).abs() < 2e-6);
        assert_timing_agrees(
            &posted,
            metrics.cycle_time_s,
            &format!("{profile}/{}", case.id),
        );
        if profile.starts_with("xyza-table") {
            let extrema = posted
                .lowered
                .moves()
                .map(|m| m.to[3])
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
                    (a.min(x), b.max(x))
                });
            assert!(extrema.1 - extrema.0 > 400.0);
            assert!(posted.program.text.lines().any(|line| {
                line.split_ascii_whitespace()
                    .filter_map(|w| w.strip_prefix('A').and_then(|v| v.parse::<f64>().ok()))
                    .any(|a| a.abs() > 360.0)
            }));
        }
        if profile == "xyzac-tight" {
            let (item, rewind) = posted
                .lowered
                .items
                .iter()
                .enumerate()
                .find_map(|(i, item)| match item {
                    LoweredItem::Reposition(rewind)
                        if rewind.reason == RepositionReason::Rewind =>
                    {
                        Some((i, rewind))
                    }
                    _ => None,
                })
                .expect("tight profile must rewind on precession");
            let [retract, unwind, .., approach] = rewind.expanded.as_slice() else {
                panic!("missing rewind legs")
            };
            assert_eq!(retract.semantic, MoveKind::Retract);
            assert_eq!(unwind.from[..3], unwind.to[..3]);
            assert!((unwind.from[5] - unwind.to[5]).abs() > 180.0);
            assert_eq!(approach.from[3..], approach.to[3..]);
            let ranges: Vec<_> = posted
                .program
                .move_lines
                .iter()
                .filter(|map| map.item == item)
                .map(|map| map.lines.unwrap())
                .collect();
            assert_eq!(ranges.len(), rewind.expanded.len());
            assert!(ranges.windows(2).all(|p| p[0].last < p[1].first));
            let unwind_block = posted
                .program
                .text
                .lines()
                .nth(ranges[1].first - 1)
                .unwrap();
            assert!(unwind_block.starts_with("G0 C"), "{unwind_block}");
        }
    }
}

fn assert_timing_agrees(posted: &PostedCase, achievable: f64, label: &str) {
    let lowered = posted.lowered.total_time_s;
    let post = &posted.program;
    let work = posted
        .machine
        .kinematics(&Setup {
            work_from_part: chipwise_kinematics::IDENTITY,
            ..posted.setup.clone()
        })
        .unwrap();
    let config = tcp::commanded_config(&post.machine_config, posted.setup.start_joints);
    let program = chipwise_sim::motion::decode_with_tools(
        &post.text,
        &config,
        work.as_ref(),
        &[],
        None,
        &post.gauge_lengths,
    );
    // The post can add rotary positioning at a tool change. These turns
    // contribute to the decoded cycle but have no corresponding lowered move.
    let positioning = program
        .moves
        .iter()
        .filter(|motion| post.rotary_position_lines.contains(&motion.line))
        .map(|motion| motion.t1 - motion.t0)
        .sum::<f64>();
    // A pivot post stops at each end of its turning blocks; the post says
    // how much time that adds to the plan (#361).
    let stops = post.checks.pivot_stop_s;
    let error = (achievable - lowered - positioning - stops).abs() / achievable;
    assert!(
        error <= 0.01,
        "{label}: lowered {lowered:.6} s + positioning {positioning:.6} s + pivot stops {stops:.6} s, decoded {achievable:.6} s ({:.3}% difference)",
        100.0 * error
    );
}

#[derive(serde::Deserialize)]
struct MotionBaseline {
    nominal_cycle_time_s: f64,
    cycle_time_s: f64,
    cycle_time_ratio: f64,
    max_winding_deg: BTreeMap<String, f64>,
    joint_velocity_warnings: usize,
}

#[test]
fn blade_posted_cycle_and_winding() {
    let baselines: BTreeMap<String, MotionBaseline> = serde_json::from_str(include_str!(
        "../../../cam/acceptance/metrics/reference/coupon/turbine-blade/ball4.motion.fast.baseline.json"
    ))
    .unwrap();
    let case = cases()
        .into_iter()
        .find(|case| case.id == BLADE_CASE_ID)
        .unwrap();
    let mut one_way = case.clone();
    one_way.operations[0] = reference_operation(None);
    let nominal = motion(&case, Level::L3).unwrap().cycle_time_s;
    let warn = tcp::Options {
        feed_limit: tcp::FeedLimit::Warn,
        ..tcp::Options::default()
    };
    for profile in ["xyzac-table-table", "xyzbc-head-table"] {
        // Keep the deliberate overspeed winding stress run on the original
        // bodyless kinematics. The balanced programs below use the full
        // machine profiles and exercise their collision geometry.
        let mut profile_data = profiles::named(profile).unwrap().machine().clone();
        profile_data.additional_fields.remove("bodies");
        profile_data
            .additional_fields
            .remove("body_collision_exclusions");
        let machine = MachineModel::from_machine(&profile_data).unwrap();
        let original =
            post_with_machine(&one_way, machine, "iso-tcp", &warn, Rigid::identity()).unwrap();
        let decoded_original = original.decode(0.18).unwrap();
        let before = &decoded_original.motion;
        assert_timing_agrees(&original, before.cycle_time_s, profile);
        assert!(before.joint_velocity_warnings.unwrap() > 10_000);
        assert_eq!(
            original.program.joint_velocity_warnings.len(),
            before.joint_velocity_warnings.unwrap(),
            "{profile}: post and decoder disagree on joint velocity warnings"
        );
        assert!(before.max_winding_deg["C"] > 18_000.0);

        let continuous = profile_data
            .rotaries
            .iter_mut()
            .find(|axis| axis.name.eq_ignore_ascii_case("C"))
            .unwrap();
        continuous.prefer_unwound = true;
        let preferred_machine = MachineModel::from_machine(&profile_data).unwrap();
        let preferred = post_with_machine(
            &one_way,
            preferred_machine,
            "iso-tcp",
            &warn,
            Rigid::identity(),
        )
        .unwrap();
        let preferred_winding = preferred.lowered.max_winding_deg["C"];
        assert!(
            preferred_winding < 720.0,
            "{profile}: {preferred_winding} degrees"
        );
        let mut rewinds = 0;
        for item in &preferred.lowered.items {
            let LoweredItem::Reposition(reposition) = item else {
                continue;
            };
            if reposition.reason != RepositionReason::Rewind {
                continue;
            }
            rewinds += 1;
            let source = reposition.expanded[0].source;
            let span = &one_way.operations[0].path.spans[source.span as usize];
            if let Span::Simultaneous { samples, .. } = span
                && let Some(before) = source.index.checked_sub(1)
            {
                assert!(
                    samples[before as usize].kind != MoveKind::Cut
                        || samples[source.index as usize].kind != MoveKind::Cut,
                    "{profile}: rewind interrupted cut at {source:?}"
                );
            }
        }
        eprintln!(
            "{profile} original: {:.6} s, {} warnings, C {:.6} degrees; prefer unwound: C {preferred_winding:.6} degrees, {rewinds} rewinds",
            before.cycle_time_s,
            before.joint_velocity_warnings.unwrap(),
            before.max_winding_deg["C"],
        );

        for dialect in ["iso-tcp", "linuxcnc-tcp"] {
            let label = format!("{profile}/{dialect}");
            let posted = post_case(
                &case,
                L4Options {
                    dialect,
                    ..L4Options::new(profile)
                },
            )
            .unwrap();
            let decoded = posted.decode(0.18).unwrap();
            let actual = &decoded.motion;
            let expected = &baselines[&label];
            let check = |field, observed: f64, baseline: f64, relative: f64| {
                assert!(
                    (observed - baseline).abs() <= 0.000_002_f64.max(relative * baseline.abs()),
                    "{label} {field}: observed {observed}, baseline {baseline}"
                );
            };
            check(
                "nominal_cycle_time_s",
                nominal,
                expected.nominal_cycle_time_s,
                0.000_01,
            );
            check(
                "cycle_time_s",
                actual.cycle_time_s,
                expected.cycle_time_s,
                0.000_01,
            );
            check(
                "cycle_time_ratio",
                actual.cycle_time_s / nominal,
                expected.cycle_time_ratio,
                0.0,
            );
            assert_eq!(actual.max_winding_deg.len(), expected.max_winding_deg.len());
            for (joint, &baseline) in &expected.max_winding_deg {
                check(
                    joint.as_str(),
                    actual.max_winding_deg[joint],
                    baseline,
                    0.000_01,
                );
            }
            assert_eq!(
                actual.joint_velocity_warnings,
                Some(expected.joint_velocity_warnings)
            );
            assert_timing_agrees(&posted, actual.cycle_time_s, &label);
            assert_eq!(actual.joint_velocity_warnings, Some(0), "{label}");
            assert!(posted.program.joint_velocity_warnings.is_empty());
            assert!(
                actual.cycle_time_s <= case.benchmark.unwrap().cycle_time_s,
                "{label}: {} s",
                actual.cycle_time_s
            );
            let net_winding = posted
                .lowered
                .moves()
                .next()
                .zip(posted.lowered.moves().last())
                .map(|(a, b)| (b.to[5] - a.from[5]).abs())
                .unwrap();
            assert!(
                net_winding <= 360.0 + 1e-8,
                "{label}: net C {net_winding} degrees"
            );
            eprintln!(
                "{label} balanced and clamped: nominal {nominal:.6} s, achievable {:.6} s, lower {:.6} s, ratio {:.6}, winding {:?}, net C {net_winding:.6}",
                actual.cycle_time_s,
                posted.lowered.total_time_s,
                actual.cycle_time_s / nominal,
                actual.max_winding_deg,
            );
        }
    }
}

pub(crate) fn pocket_with_rewind(base: &Case) -> Case {
    let mut case = base.clone();
    let machine = profiles::named("xyzac-tight").unwrap();
    let kin = machine.kinematics(&Setup::default()).unwrap();
    let samples = (0..=90)
        .map(|i| PoseSample {
            tip: Point3::new(f64::from(i) / 5.0, 0.0, 35.0),
            axis: Unit3::new(Vec3::from_array(
                kin.forward([0., 0., 0., 20., 0., f64::from(i) * 5.]).axis,
            ))
            .unwrap(),
            kind: MoveKind::Rapid,
            feed: Feed::Rapid,
            contact: None,
            tag: Default::default(),
        })
        .collect();
    case.operations.push(Operation {
        path: Toolpath {
            op: OpId("clearance-precession".into()),
            tool: case.operations[0].path.tool.clone(),
            spans: vec![Span::Simultaneous {
                samples,
                rule: InterpRule::TipLinearAxisSlerp,
            }],
            tolerance: Default::default(),
        },
        allowance_mm: 0.0,
        target_faces: Vec::new(),
    });
    case
}

#[test]
fn posted_program_bytes_are_repeatable_with_one_or_default_rayon_threads() {
    let case = cases()
        .into_iter()
        .find(|case| case.id.contains("groove"))
        .unwrap();
    let options = selected_machine("xyza-table-tcp", None);
    let post = || post_case(&case, options).unwrap().program.text;
    let serial_pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let serial = serial_pool.install(post);
    assert_eq!(serial, post());
    assert_eq!(serial, post());
}

#[test]
fn l4_collision_witness_maps_to_its_physical_nc_line_and_canonical_sample() {
    let groove = cases()
        .into_iter()
        .find(|case| case.id.contains("groove"))
        .unwrap();
    let mutation = groove
        .mutations
        .iter()
        .find(|m| m.name == "reverse-radial-tool-axis")
        .unwrap();
    let edited = mutation.apply(&groove).unwrap();
    let options = selected_machine("xyza-table-tcp", None);
    let report = check_case_with_l4(&edited, &RunOptions::default(), options).unwrap();
    assert!(!report.passed);
    let posted = post_case(&edited, options).unwrap();
    let metrics = report.metrics.unwrap();
    let witness = &metrics.collisions[0];
    assert_eq!(witness.location.op_id.as_deref(), Some("mill-helix"));
    assert!(posted.program.move_lines.iter().any(|entry| {
        entry
            .lines
            .is_some_and(|lines| lines.contains(witness.line))
            && posted.lowered.ops[entry.operation].0 == "mill-helix"
            && Some(entry.source.span as usize) == witness.location.span
            && Some(entry.source.index as usize) == witness.location.item
    }));
}

#[test]
fn run_options_remain_copy_and_l4_accepts_borrowed_cli_strings() {
    let options = RunOptions::default();
    let copy = |options: &RunOptions| *options;
    assert_eq!(copy(&options), options);

    let machine = String::from("xyz");
    let dialect = String::from("iso-tcp");
    let case = cases()
        .into_iter()
        .find(|case| case.id.contains("pocket"))
        .unwrap();
    let options = L4Options {
        dialect: &dialect,
        ..L4Options::new(&machine)
    };
    let bundled = post_case(&case, options).unwrap();
    let file_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../chipwise-kinematics/profiles/xyz.json"
    );
    let loaded = post_case(&case, L4Options::new(file_path)).unwrap();
    assert_eq!(
        bundled.machine.bodies().len(),
        loaded.machine.bodies().len()
    );
    assert_eq!(bundled.lowered, loaded.lowered);
    assert_eq!(bundled.program.text, loaded.program.text);
}

#[test]
fn cycle_time_gate_can_select_the_jerk_limited_metric() {
    use crate::benchmark::{CycleTimeModel, Limits};
    use crate::gate::Threshold;

    let mut case = cases()
        .into_iter()
        .find(|case| case.id.contains("stepped-block"))
        .unwrap();
    case.benchmark = Some(Limits {
        leftover_mean: Threshold::with_spacing(1.0, 0.0),
        cut_axis_step_deg: 180.0,
        cut_rotary_acceleration_deg_s2: 1000.0,
        cut_rotary_step_deg: 360.0,
        rewind_count: 0,
        cycle_time_s: 1000.0,
        cycle_time_model: CycleTimeModel::JerkLimited,
    });
    let options = RunOptions {
        run_mutations: false,
        ..RunOptions::default()
    };
    let l4 = selected_machine("xyz", None);
    let jerk = run_case_with_l4(&case, &options, l4).unwrap();
    let jerk_metrics = jerk.metrics.as_ref().unwrap();
    let estimate = jerk_metrics.cycle_time_jerk_s.unwrap();
    let gate = jerk
        .gates
        .iter()
        .find(|g| g.name == "cycle-time/jerk-limited")
        .unwrap();
    assert!(gate.pass && gate.value == Some(estimate) && estimate > 0.0);

    let no_machine = crate::run_case(&case, &options).unwrap();
    let gate = no_machine
        .gates
        .iter()
        .find(|g| g.name == "cycle-time/jerk-limited")
        .unwrap();
    assert!(!gate.pass && gate.value.is_none());

    case.benchmark.as_mut().unwrap().cycle_time_model = CycleTimeModel::Nominal;
    let nominal = run_case_with_l4(&case, &options, l4).unwrap();
    let gate = nominal
        .gates
        .iter()
        .find(|g| g.name == "cycle-time/nominal")
        .unwrap();
    let metrics = nominal.metrics.unwrap();
    assert!(gate.pass && gate.value == metrics.nominal_cycle_time_s && gate.value.is_some());
    assert_eq!(
        metrics.nominal_cycle_time_s,
        jerk_metrics.nominal_cycle_time_s
    );
    assert_eq!(metrics.cycle_time_s, jerk_metrics.cycle_time_s);
    assert!(
        serde_json::to_value(metrics)
            .unwrap()
            .get("cycle_time_jerk_s")
            .is_none()
    );
}

#[test]
fn full_l4_reports_an_unreachable_mounting_and_keeps_following_mountings() {
    let mut case = cases()
        .into_iter()
        .find(|case| case.id.contains("pocket"))
        .unwrap();
    assert_eq!(case.transforms[0].name, "side-90-x");
    case.transforms.push(crate::NamedTransform {
        name: "reachable-after-failure".to_owned(),
        rigid: chipwise_geom::Rigid::identity(),
    });
    let options = RunOptions {
        tier: crate::Tier::Full,
        spacing_mm: Some(0.18),
        run_mutations: false,
        ..RunOptions::default()
    };
    let report = run_case_with_l4(&case, &options, L4Options::new("xyz")).unwrap();
    assert!(report.gates.iter().all(|g| g.pass));
    assert!(!report.passed);
    let [failed, passed] = report.transforms.as_slice() else {
        panic!("expected both mounting reports");
    };
    assert_eq!(failed.name, "side-90-x");
    assert!(!failed.passed);
    assert!(failed.metrics.is_none());
    assert_eq!(failed.gates[0].name, "rigid/lowering");
    assert!(
        failed.gates[0]
            .metric
            .contains("Unreachable tool direction"),
        "{:?}",
        failed.gates
    );
    assert_eq!(passed.name, "reachable-after-failure");
    assert!(passed.passed, "{:?}", passed.gates);

    let checked = check_case_with_l4(&case, &options, L4Options::new("xyz")).unwrap();
    let mut baseline = report;
    // A reference and a reachable transformed replay both collect engagement
    // in a full report. Every other field must agree with the focused check.
    for metrics in baseline.metrics.iter_mut().chain(
        baseline
            .transforms
            .iter_mut()
            .filter_map(|t| t.metrics.as_mut()),
    ) {
        assert!(metrics.engagement_max_deg.take().unwrap() > 0.0);
        assert!(metrics.engagement_p95_deg.take().unwrap() > 0.0);
        assert!(metrics.axial_engagement_max_mm.take().unwrap() > 0.0);
        assert!(metrics.air_cut_fraction.take().is_some());
        assert!(metrics.engagement_evidence.take().is_some());
    }
    assert_eq!(checked, baseline);
}

#[test]
fn posted_table_cut_maps_every_interval_to_its_source() {
    let mut case = cases()
        .into_iter()
        .find(|c| c.id.contains("pocket"))
        .unwrap();
    case.operations.truncate(1);
    let machine = profiles::named("xyza-table").unwrap();
    let kin = machine.kinematics(&Setup::default()).unwrap();
    let samples = (0..=7)
        .map(|i| {
            let s = f64::from(i);
            let pose = kin.forward([0.02 * s, 0., 40., 0.25 * s, 0., 0.]);
            PoseSample {
                tip: pose.tip.into(),
                axis: Unit3::new(pose.axis.into()).unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(600.),
                contact: None,
                tag: Default::default(),
            }
        })
        .collect();
    case.operations[0].path.spans = vec![Span::Simultaneous {
        samples,
        rule: InterpRule::TipLinearAxisSlerp,
    }];
    let posted = post_with_machine(
        &case,
        machine,
        "linuxcnc-pivot",
        &tcp::Options {
            path_mode: Some(chipwise_post::PathMode::Exact),
            ..Default::default()
        },
        Rigid::identity(),
    )
    .unwrap();
    let line = posted
        .program
        .decoded_moves
        .iter()
        .find(|m| m.index_steps == 7)
        .unwrap_or_else(|| panic!("{}", posted.program.text))
        .line;
    let replay = posted.decode(0.5).unwrap();
    assert!(replay.fidelity_gates.iter().all(|g| g.pass));
    let mut intervals = replay
        .motion
        .origins
        .iter()
        .zip(&replay.physical_lines)
        .filter(|(_, l)| **l == line)
        .map(|(m, _)| m.item)
        .collect::<Vec<_>>();
    intervals.dedup();
    let intended = posted
        .lowered
        .moves()
        .filter(|m| m.semantic == MoveKind::Cut)
        .map(|m| m.source.index as usize)
        .collect::<Vec<_>>();
    assert_eq!(intended.len(), 7);
    assert_eq!(intervals, intended);
}
