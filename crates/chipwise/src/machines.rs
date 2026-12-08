//! The machines a job can name beside the bundled ones.
//!
//! The catalog is one per process. A host installs its machines once,
//! before it makes its first [crate::Engine]; an engine made without that
//! plans on the bundled machines alone. The library never reads the
//! environment for them.

use std::path::Path;

pub use chipwise_kinematics::MachineModel;

use crate::Error;

/// Add `machines` to the bundled ones for this process. Each needs a name
/// no bundled or other installed machine has.
///
/// Fails after an [crate::Engine] exists or a second time: plans already
/// made, and their cached results, name machines from the catalog in use.
pub fn install(machines: Vec<MachineModel>) -> Result<(), Error> {
    chipwise_cam::install_machines(machines).map_err(Error::Catalog)
}

/// Read the machine profiles of a directory, with the body meshes each
/// names: every `.json`, `.yaml` and `.yml` file, in file name order.
pub fn in_directory(directory: &Path) -> Result<Vec<MachineModel>, Error> {
    chipwise_cam::machines_in_directory(directory).map_err(Error::Catalog)
}
