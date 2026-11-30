//! Replay of `link_mold_window_timing` in chipwise-camcore at 951ab45.
//! The fixture records all query arguments and outcomes from the link stage,
//! including repeated calls and the actual line/helix geometries. It was
//! captured at `scene_clear`, `exterior_scene` and `park` in `link/check.rs`.
//!
//! Run `cargo test -p chipwise-contact --release --test clearance_link_timing -- --ignored --nocapture`
//! for timings, or select `--lib clearance_link_timing_work` instead of the
//! integration target to include pose, triangle and cell counts.

#[path = "clearance_link_timing/replay.rs"]
mod replay;

#[test]
#[ignore = "release benchmark with no timing gate"]
fn clearance_link_timing() {
    replay::benchmark(|_, _| {});
}
