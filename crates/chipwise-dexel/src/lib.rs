//! Part-frame stock as three Cartesian dexel grids: rays, removal history,
//! tool sweeps, the planning kernel and comparison with a part mesh.
//!
//! The kernel knows no controller and no machine. Timed joint-space programs
//! reach it through [`stock::MachineMoves`], implemented in `chipwise-sim`.

#![forbid(unsafe_code)]

pub mod part;
pub mod stock;
pub mod sweep;
pub mod tool;
mod verdict;
