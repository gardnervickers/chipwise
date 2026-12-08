//! Part-frame stock as three Cartesian dexel grids: rays, removal history,
//! tool sweeps and the planning kernel. Judging a swept stock against a
//! part is `chipwise-sim`'s `verdict`.
//!
//! The kernel knows no controller and no machine. Timed joint-space programs
//! reach it through [`stock::MachineMoves`], implemented in `chipwise-sim`.

#![forbid(unsafe_code)]

pub mod part;
pub mod stock;
pub mod sweep;
pub mod tool;
