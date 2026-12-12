//! Machine definitions for one or more [crate::Engine] instances.
//!
//! Set [crate::EngineOptions::machines] before making an engine. Its plans
//! keep the selected catalog, including loaded meshes. Engines never consult
//! the standalone application's machine directory.

use std::path::Path;

pub use chipwise_cam::MachineCatalog as Catalog;
pub use chipwise_kinematics::MachineModel;

use crate::Error;

/// Freeze extra machines for an engine. Names must be unique and must
/// not shadow a bundled name or alias.
pub fn catalog(machines: Vec<MachineModel>) -> Result<Catalog, Error> {
    Catalog::new(machines).map_err(Error::Catalog)
}

/// Read the machine profiles of a directory, with the body meshes each
/// names: every `.json`, `.yaml` and `.yml` file, in file name order.
pub fn in_directory(directory: &Path) -> Result<Vec<MachineModel>, Error> {
    chipwise_cam::machines_in_directory(directory).map_err(Error::Catalog)
}
