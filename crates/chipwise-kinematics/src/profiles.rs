//! Generic machine fixtures shared by planning, simulation and tests.
#![warn(missing_docs)]

use crate::{MachineModel, ProfileError};

/// Names accepted by [named].
pub const NAMES: &[&str] = &[
    "xyz",
    "xyz-rigid-tap",
    "xyza-table",
    "xyza-table-tcp",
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
        // A plain fourth axis has no TCP: the post does the pivot
        // arithmetic. The TCP variant is the same machine with the
        // controller's G43.4/G43.5 tool-centre-point control.
        "xyza-table" => include_str!("../profiles/xyza-table.json"),
        "xyza-table-tcp" => {
            let mut machine = named("xyza-table")?.machine().clone();
            machine.name = name.into();
            machine.tcp = Some(Default::default());
            return MachineModel::from_machine(&machine);
        }
        "xyzac-table-table" => include_str!("../profiles/xyzac-table-table.json"),
        "xyzbc-head-table" => include_str!("../profiles/xyzbc-head-table.json"),
        "xyzbc-head-head" => include_str!("../profiles/xyzbc-head-head.json"),
        "xyzac-tight" => include_str!("../profiles/xyzac-tight.json"),
        _ => return Err(ProfileError::UnknownMachine(name.into())),
    };
    MachineModel::from_json(json)
}
