//! Controller readback, joint-space motion, and part-frame stock verification.

#![forbid(unsafe_code)]

pub mod lowered;
pub mod motion;
pub mod playback;
pub mod verdict;

mod joint;
