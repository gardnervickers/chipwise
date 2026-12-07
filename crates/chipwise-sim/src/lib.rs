//! Controller readback, joint-space motion, and part-frame stock verification.

#![forbid(unsafe_code)]

pub mod lowered;
pub mod motion;
pub mod playback;

mod joint;

/// The dexel kernel's stock API, with replay of timed joint moves.
pub mod stock {
    pub use crate::joint::{
        simulate, simulate_from, simulate_from_until, simulate_from_with_removal_until,
        simulate_with_transfer, simulate_with_transfer_and_removal_until,
        simulate_with_transfer_until,
    };
    pub use chipwise_dexel::stock::*;
}

pub use chipwise_dexel::{part, sweep, tool};
