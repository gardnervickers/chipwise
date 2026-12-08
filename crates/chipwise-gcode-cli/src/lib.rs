//! Native simulation used by the chipwise-gcode sim command.

mod alignment;
mod fixtures;
mod simulation;

pub use alignment::{Operation, simulate_aligned_program, simulate_chain};

pub use simulation::simulate_program;
