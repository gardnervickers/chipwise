//! Pins how the server maps, validates and labels operation kinds and
//! parameters, so its tables can move into the strategy specs unchanged.

use std::collections::BTreeSet;

use chipwise_cam::engine::NextRegistry;
use serde_json::{Map, Value, json};

use crate::{draft, presentation};

/// Keys and kinds named anywhere in the server's tables, plus the catalog.
const KEYS: &[&str] = &[
    "Drill",
    "Pocket",
    "adaptive",
    "angle",
    "angle_deg",
    "arc",
    "arc_with_line",
    "auto",
    "automatic",
    "available",
    "avoid",
    "bore",
    "boreEntryZ",
    "boreFinishAllowance",
    "bore_entry_z_mm",
    "bore_finish_allowance_mm",
    "bottom_allowance_mm",
    "bottom_up",
    "boundary",
    "boundaryCleanup",
    "boundary_cleanup",
    "breakthrough",
    "breakthrough_mm",
    "chamferWidth",
    "chipClearance",
    "chip_clearance",
    "clearance",
    "clearance_z_mm",
    "climb",
    "compensation",
    "computer",
    "containment",
    "conventional",
    "cutDirection",
    "cut_direction",
    "depth",
    "depthReference",
    "depthZ",
    "depth_reference",
    "depth_z_mm",
    "display_name",
    "drill",
    "drillDepth",
    "drillPointAngle",
    "drillTipLength",
    "drillTipZ",
    "drill_depth_mm",
    "drill_point_angle_deg",
    "drill_tip_length_mm",
    "drill_tip_z_mm",
    "dwell",
    "editableParams",
    "editable_params",
    "feed",
    "feed_mm_min",
    "finishPasses",
    "finishStepdown",
    "finishStrategies",
    "finishStrategy",
    "finish_strategies",
    "finish_strategy",
    "floating",
    "floating_holder",
    "floorOffset",
    "floorZ",
    "floor_offset_mm",
    "floor_z_mm",
    "fullDiameterDepth",
    "full_diameter_depth_mm",
    "height",
    "holdingTabs",
    "holeEntryZ",
    "hole_entry_z_mm",
    "holes",
    "id",
    "in_process",
    "lead",
    "leadInLine",
    "leadInPerpendicular",
    "leadInRadius",
    "leadInSweep",
    "leadInVertical",
    "leadOutDifferent",
    "leadOutLine",
    "leadOutPerpendicular",
    "leadOutRadius",
    "leadOutSweep",
    "leadOutVertical",
    "leadOverlap",
    "lead_in_line_mm",
    "lead_in_perpendicular",
    "lead_in_radius_mm",
    "lead_in_sweep_deg",
    "lead_in_vertical_radius_mm",
    "lead_out_different",
    "lead_out_line_mm",
    "lead_out_perpendicular",
    "lead_out_radius_mm",
    "lead_out_sweep_deg",
    "lead_out_vertical_radius_mm",
    "lead_overlap_mm",
    "leave",
    "leaveFloors",
    "leaveWalls",
    "left",
    "line",
    "linking",
    "machine",
    "manual",
    "maxFanning",
    "maxFeed",
    "maxSegment",
    "maxTilt",
    "maxX",
    "maxY",
    "max_engagement_pct",
    "max_fanning_deg_per_mm",
    "max_segment_mm",
    "max_tilt_deg",
    "minRestVolume",
    "minX",
    "minY",
    "minimum_rest_volume_mm3",
    "mm",
    "modelBoreDepth",
    "modelBoreEndZ",
    "modelTipLimitZ",
    "model_bore_depth_mm",
    "model_bore_end_z_mm",
    "model_tip_limit_z_mm",
    "name",
    "nativeKind",
    "nearRuledTolerance",
    "near_ruled_tolerance_mm",
    "none",
    "offset",
    "offsetPasses",
    "offset_passes",
    "oneWay",
    "parallel",
    "passAngle",
    "pass_angle_deg",
    "passes",
    "pattern",
    "peck",
    "peck_mm",
    "pick",
    "pitch",
    "pitch_mm",
    "plunge",
    "plunge_mm_min",
    "pocket",
    "positions",
    "profileId",
    "profileStart",
    "ra",
    "radialEngagementPct",
    "radialPasses",
    "radial_allowance_mm",
    "radial_passes",
    "raster",
    "reason",
    "referenceAllowance",
    "referenceCornerRadius",
    "referenceDiameter",
    "reference_allowance_mm",
    "reference_corner_radius_mm",
    "reference_diameter_mm",
    "reference_tool",
    "rest",
    "restOverlap",
    "restSlope",
    "restSource",
    "restTolerance",
    "rest_overlap_mm",
    "rest_slope_deg",
    "rest_source",
    "rest_tolerance_mm",
    "retract",
    "retractR",
    "right",
    "rigid",
    "rough3d",
    "roughing",
    "roughingFeed",
    "roughingStepdown",
    "roughingStepover",
    "roughing_feed_mm_min",
    "roughing_stepdown_mm",
    "roughing_stepover_mm",
    "rpm",
    "rpmMax",
    "rpmMin",
    "s",
    "scallop",
    "scallopHeight",
    "slopeMax",
    "slopeMin",
    "slope_from_deg",
    "slope_to_deg",
    "spindle_rpm",
    "springPasses",
    "spring_passes",
    "start_point",
    "stepdown",
    "stepdown_mm",
    "stepover",
    "stepoverPct",
    "stepover_mm",
    "stickout",
    "stickout_mm",
    "stockToLeave",
    "stock_to_leave_mm",
    "strategies",
    "strategy",
    "surface_finish_ra",
    "tabCount",
    "tabHeight",
    "tabPlacement",
    "tabPositions",
    "tabShape",
    "tabSpacing",
    "tabWidth",
    "tabs",
    "tapMode",
    "tap_mode",
    "threadDirection",
    "threadHand",
    "threadMill",
    "thread_direction",
    "thread_hand",
    "tipOffset",
    "tool",
    "toolId",
    "top_down",
    "totalDepth",
    "total_depth_mm",
    "typed",
    "waterline",
    "wear",
    "width_mm",
    "zigzag",
];

const KINDS: &[&str] = &[
    "adaptive",
    "bore",
    "chamfer",
    "contour",
    "deburr",
    "drill",
    "edge_chamfer",
    "face",
    "facing",
    "finish",
    "finish_3d",
    "flatFinish",
    "flat_finish",
    "floor_finish",
    "holes",
    "outside_profile",
    "parallel",
    "parallel_finish",
    "peck",
    "pocket",
    "pocket_roughing",
    "profile",
    "rest",
    "rest-rough",
    "restRough",
    "rest_pocket",
    "rest_rough",
    "rough3d",
    "roughing",
    "scallop",
    "scallop_finish",
    "spot",
    "spot_drill",
    "swarf",
    "swarf_finish",
    "tap",
    "tapping",
    "thread",
    "threadMill",
    "thread_mill",
    "wallFinish",
    "wall_finish",
    "waterline",
    "waterline_finish",
];

fn probes() -> Vec<Value> {
    vec![
        Value::Null,
        json!(true),
        json!("x"),
        json!("climb"),
        json!("adaptive"),
        json!("rest"),
        json!(-1.0),
        json!(0.0),
        json!(0.5),
        json!(1.0),
        json!(2.5),
        json!(90.0),
        json!(101.0),
        json!(300.0),
        json!(5000.0),
        json!(1.0e9),
        json!([1.0, 2.0]),
        json!("1,2"),
        json!({"minX": 0, "maxX": 1, "minY": 0, "maxY": 1}),
    ]
}

fn snapshot() -> Value {
    let catalog = draft::engine_catalog();
    let mut keys: BTreeSet<String> = KEYS.iter().map(|key| key.to_string()).collect();
    let mut kinds: BTreeSet<String> = KINDS.iter().map(|kind| kind.to_string()).collect();
    for entry in catalog {
        kinds.insert(entry["id"].as_str().unwrap().into());
        for key in entry["editable_params"].as_array().unwrap() {
            keys.insert(key.as_str().unwrap().into());
        }
    }
    kinds.extend(NextRegistry::production().kinds().map(String::from));
    for choice in presentation::operation_kinds() {
        kinds.insert(choice["id"].as_str().unwrap().into());
    }
    kinds.insert("__unknown__".into());
    let settings = [
        json!({}),
        json!({"machine": {"maxFeed": 1000.0, "rpmMin": 100.0, "rpmMax": 20000.0}}),
    ];
    // Each key's probe results as indexes into one table of messages.
    let mut messages: Vec<Option<String>> = vec![None];
    let mut by_key = Map::new();
    for key in &keys {
        let errors: Vec<String> = settings
            .iter()
            .flat_map(|settings| {
                probes()
                    .into_iter()
                    .map(move |probe| draft::param_error(key, &probe, settings))
            })
            .map(|error| {
                let index = messages
                    .iter()
                    .position(|seen| *seen == error)
                    .unwrap_or_else(|| {
                        messages.push(error);
                        messages.len() - 1
                    });
                index.to_string()
            })
            .collect();
        by_key.insert(
            key.clone(),
            json!({
                "client": draft::client_param(key),
                "unit": presentation::unit(key),
                "finish": draft::is_finish_setting(key),
                "errors": errors.join(" "),
            }),
        );
    }
    let tabs = Map::from_iter([("holdingTabs".to_string(), json!(true))]);
    let empty = Map::new();
    let pair = |kind: &str, key: &str| {
        let awaiting: String = [json!(1.0), json!("adaptive"), json!("rest")]
            .iter()
            .flat_map(|value| {
                [&empty, &tabs].map(|all| draft::awaiting_param(kind, key, value, all))
            })
            .map(|awaiting| if awaiting { 'T' } else { 'F' })
            .collect();
        json!([draft::native_param(kind, key), awaiting])
    };
    let mut by_kind = Map::new();
    for kind in &kinds {
        let native = draft::native_kind(kind);
        let mut params = Map::new();
        for key in &keys {
            let entry = pair(kind, key);
            if entry != pair("__unknown__", key) || kind == "__unknown__" {
                params.insert(key.clone(), entry);
            }
        }
        by_kind.insert(
            kind.clone(),
            json!({
                "native": native,
                "display": presentation::display_kind_id(native),
                "supported": draft::supports_kind(kind),
                "params": params,
            }),
        );
    }
    json!({
        "messages": messages,
        "keys": by_key,
        "kinds": by_kind,
    })
}

#[test]
fn server_kind_and_parameter_tables_match_the_golden() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/spec_parity.json");
    let actual = serde_json::to_string_pretty(&snapshot()).unwrap() + "\n";
    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &actual).unwrap();
    }
    let expected = std::fs::read_to_string(&path).unwrap();
    assert!(
        actual == expected,
        "server tables changed; diff against {}",
        path.display()
    );
}
