//! Static operation inspector overrides from `cam/web-next/operations.js`.

use super::{SettingOverride, Tier};

const ESSENTIAL: SettingOverride = SettingOverride {
    tier: Some(Tier::Essential),
    ..SettingOverride::EMPTY
};
const STANDARD: SettingOverride = SettingOverride {
    tier: Some(Tier::Standard),
    ..SettingOverride::EMPTY
};
const ADVANCED: SettingOverride = SettingOverride {
    tier: Some(Tier::Advanced),
    ..SettingOverride::EMPTY
};

const fn choices(choices: &'static [&'static str]) -> SettingOverride {
    SettingOverride {
        choices: Some(choices),
        ..SettingOverride::EMPTY
    }
}

const LINKING: SettingOverride = choices(&["oneWay", "zigzag"]);
const DRILL_CYCLE: SettingOverride = SettingOverride {
    choices: Some(&["G81", "G83", "G73", "G82"]),
    ..ESSENTIAL
};
const PROFILE_LEADS: &[&str] = &["line", "arc", "arc_with_line", "none"];
const TAP_MODES: &[&str] = &["rigid", "floating", "threadMill", "manual"];

// Essential tiers follow the inspector's preferred keys. The inspector ranks
// available fields at runtime to fill its three primary rows.
pub(super) const FACING: &[(&str, SettingOverride)] = &[
    ("totalDepth", ESSENTIAL),
    (
        "leaveFloors",
        SettingOverride {
            label: Some("Top allowance"),
            ..ESSENTIAL
        },
    ),
    ("stepoverPct", ESSENTIAL),
    ("stepover", ESSENTIAL),
    ("stepdown", ESSENTIAL),
    (
        "pattern",
        SettingOverride {
            choices: Some(&["parallel", "zigzag", "offset"]),
            ..STANDARD
        },
    ),
    ("linking", LINKING),
    ("cutDirection", STANDARD),
];

pub(super) const ROUGHING: &[(&str, SettingOverride)] = &[
    ("radialEngagementPct", ESSENTIAL),
    ("stepdown", ESSENTIAL),
    ("stepover", ESSENTIAL),
    ("cutDirection", STANDARD),
    ("leaveWalls", STANDARD),
    ("leaveFloors", STANDARD),
];

pub(super) const ADAPTIVE_POCKET: &[(&str, SettingOverride)] = &[
    ("radialEngagementPct", ESSENTIAL),
    ("stepdown", ESSENTIAL),
    ("cutDirection", STANDARD),
    ("leaveWalls", STANDARD),
    ("leaveFloors", STANDARD),
    ("entry", choices(&["helix", "ramp", "plunge"])),
];

pub(super) const SLOT: &[(&str, SettingOverride)] = &[
    ("stepdown", ESSENTIAL),
    ("stepover", ESSENTIAL),
    ("leaveWalls", STANDARD),
    ("leaveFloors", STANDARD),
];

pub(super) const REST_ROUGH: &[(&str, SettingOverride)] =
    &[("stepdown", ESSENTIAL), ("stepover", ESSENTIAL)];

pub(super) const REST: &[(&str, SettingOverride)] = &[
    ("stepdown", ESSENTIAL),
    ("stepover", ESSENTIAL),
    (
        "finishStrategy",
        choices(&["automatic", "parallel", "waterline"]),
    ),
];

// With roughing or slotting passes, the inspector dynamically prefers the
// roughing limits and relabels stepdown and feed as finishing fields.
pub(super) const OUTSIDE_PROFILE: &[(&str, SettingOverride)] = &[
    (
        "side",
        SettingOverride {
            choices: Some(&["outside", "inside", "on"]),
            ..ESSENTIAL
        },
    ),
    ("stepdown", ESSENTIAL),
    ("finishPasses", ESSENTIAL),
    ("roughingStepdown", STANDARD),
    ("roughingStepover", STANDARD),
    ("cutDirection", STANDARD),
    ("ra", STANDARD),
    ("finishStepdownMode", choices(&["full", "value"])),
    ("breakthrough", ADVANCED),
    ("compensation", ADVANCED),
    (
        "leadInType",
        SettingOverride {
            choices: Some(PROFILE_LEADS),
            ..ADVANCED
        },
    ),
    ("leadInSize", ADVANCED),
    (
        "leadOutType",
        SettingOverride {
            choices: Some(PROFILE_LEADS),
            ..ADVANCED
        },
    ),
    ("leadOutSize", ADVANCED),
    ("profileStart", ADVANCED),
    // The inspector also offers `positions` when a saved edit uses it.
    ("tabPlacement", choices(&["auto", "pick", "typed"])),
];

pub(super) const WALL_FINISH: &[(&str, SettingOverride)] = &[
    (
        "leaveWalls",
        SettingOverride {
            label: Some("Starting radial allowance"),
            ..ESSENTIAL
        },
    ),
    ("stepdown", ESSENTIAL),
    ("cutDirection", ESSENTIAL),
    (
        "leaveFloors",
        SettingOverride {
            label: Some("Floor clearance"),
            ..STANDARD
        },
    ),
    ("ra", STANDARD),
];

pub(super) const FLAT_FINISH: &[(&str, SettingOverride)] = &[
    ("ra", ESSENTIAL),
    (
        "pattern",
        SettingOverride {
            choices: Some(&["parallel", "zigzag", "offset", "offset-outside-in"]),
            ..ESSENTIAL
        },
    ),
    ("stepover", ESSENTIAL),
    (
        "stepdown",
        SettingOverride {
            label: Some("Finishing stepdown limit"),
            ..STANDARD
        },
    ),
    ("linking", LINKING),
    ("cutDirection", STANDARD),
    ("leaveWalls", STANDARD),
    ("leaveFloors", STANDARD),
];

pub(super) const FINISH_3D: &[(&str, SettingOverride)] = &[
    ("stepover", ESSENTIAL),
    (
        "floorZ",
        SettingOverride {
            label: Some("Finish depth limit Z"),
            ..ESSENTIAL
        },
    ),
    ("stepdown", STANDARD),
    ("ra", STANDARD),
    ("cutDirection", STANDARD),
];

pub(super) const PENCIL: &[(&str, SettingOverride)] = &[("stepover", ESSENTIAL)];

pub(super) const DRILL: &[(&str, SettingOverride)] = &[
    ("cycle", DRILL_CYCLE),
    ("depth", ESSENTIAL),
    ("drillDepth", ESSENTIAL),
    ("peck", STANDARD),
    ("dwell", STANDARD),
];

pub(super) const PECK: &[(&str, SettingOverride)] = &[
    ("cycle", DRILL_CYCLE),
    ("peck", ESSENTIAL),
    ("depth", ESSENTIAL),
    ("dwell", STANDARD),
];

pub(super) const SPOT: &[(&str, SettingOverride)] = &[
    ("cycle", DRILL_CYCLE),
    ("depth", ESSENTIAL),
    ("dwell", ESSENTIAL),
    ("peck", STANDARD),
];

// The tap inspector hides `threadMill` when the current operation has no
// thread-mill alternative and does not already use that mode.
pub(super) const TAP: &[(&str, SettingOverride)] = &[
    ("thread", ESSENTIAL),
    (
        "tapMode",
        SettingOverride {
            choices: Some(TAP_MODES),
            ..ESSENTIAL
        },
    ),
    (
        "mode",
        SettingOverride {
            choices: Some(TAP_MODES),
            ..ESSENTIAL
        },
    ),
    ("depth", ESSENTIAL),
    ("pitch", STANDARD),
];

pub(super) const THREAD: &[(&str, SettingOverride)] = &[
    ("thread", ESSENTIAL),
    ("pitch", ESSENTIAL),
    ("depth", ESSENTIAL),
    (
        "tapMode",
        SettingOverride {
            choices: Some(TAP_MODES),
            ..STANDARD
        },
    ),
];

pub(super) const BORE: &[(&str, SettingOverride)] = &[
    ("depth", ESSENTIAL),
    ("stepdown", ESSENTIAL),
    ("stepover", ESSENTIAL),
    ("leaveWalls", STANDARD),
    ("leaveFloors", STANDARD),
];

pub(super) const CHAMFER: &[(&str, SettingOverride)] = &[
    ("chamferWidth", ESSENTIAL),
    ("angle", ESSENTIAL),
    ("tipOffset", ESSENTIAL),
    ("cutDirection", STANDARD),
];
