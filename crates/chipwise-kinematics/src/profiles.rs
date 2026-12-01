//! Generic TCP machine fixtures shared by planning, simulation and tests.
#![warn(missing_docs)]

use crate::{MachineModel, ProfileError};

/// Names accepted by [named].
pub const NAMES: &[&str] = &[
    "xyz",
    "xyz-rigid-tap",
    "xyza-table",
    "xyzac-table-table",
    "xyzbc-head-table",
    "xyzbc-head-head",
    "xyzac-tight",
];

/// Load a bundled generic machine from its embedded JSON record.
pub fn named(name: &str) -> Result<MachineModel, ProfileError> {
    let json = match name {
        "xyz" => include_str!("../profiles/xyz.json"),
        "xyz-rigid-tap" => {
            let mut machine = named("xyz")?.machine().clone();
            machine.name = name.into();
            machine.rigid_tapping = true;
            return MachineModel::from_machine(&machine);
        }
        "xyza-table" => include_str!("../profiles/xyza-table.json"),
        "xyzac-table-table" => include_str!("../profiles/xyzac-table-table.json"),
        "xyzbc-head-table" => include_str!("../profiles/xyzbc-head-table.json"),
        "xyzbc-head-head" => include_str!("../profiles/xyzbc-head-head.json"),
        "xyzac-tight" => include_str!("../profiles/xyzac-tight.json"),
        _ => return Err(ProfileError::UnknownMachine(name.into())),
    };
    MachineModel::from_json(json)
}
