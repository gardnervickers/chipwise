//! Cutter and assembly solids of revolution and profile queries.
//!
//! Tool-frame lengths are in millimetres, with `z = 0` at the programmed
//! tip, `+z` toward the spindle, and `r >= 0` measured radially from the
//! tool axis. Place a profile in the part frame with the unit axis directed
//! from tip to spindle. Constructor angles are radians. Catalog adapters
//! convert the degrees used by `chipwise-tools`.
//!
//! [CutterShape] records a named envelope and [Cutter] carries its authoritative
//! [Profile]. [Assembly] stacks the exposed cutter, neck, shank, holder, and
//! spindle nose. [Band] and [BoundingCylinder] expose exact contact surfaces
//! and conservative pruning bounds. Profiles also support distance queries,
//! Minkowski allowance, and inverse-tool sweeps.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod assembly;
mod error;
mod from_tools;
mod offset;
mod profile;
mod shapes;

pub use assembly::{
    Assembly, AssemblyGeometry, AssemblyIssue, AxialCylinder, Component, ComponentKind,
};
pub use error::CutterError;
pub use from_tools::{MappedAssembly, MappedCutter, MappingNote};
pub use profile::{
    Band, BandSurface, BoundingCylinder, Profile, ProfilePoint, ProfileSegment, SegmentRole,
};
pub use shapes::{BarrelForm, Cutter, CutterShape};
