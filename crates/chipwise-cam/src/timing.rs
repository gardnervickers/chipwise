//! Opt-in wall clock timing for the native planner.

use std::{sync::OnceLock, time::Instant};

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some())
}

pub(crate) struct Stage<'a> {
    name: &'a str,
    start: Option<Instant>,
}

pub(crate) fn stage(name: &str) -> Stage<'_> {
    Stage {
        name,
        start: enabled().then(Instant::now),
    }
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        if let Some(start) = self.start {
            eprintln!(
                "chipwise-cam timing: {} {:.3} ms",
                self.name,
                start.elapsed().as_secs_f64() * 1000.
            );
        }
    }
}

pub(crate) fn reused(id: &str) {
    if enabled() {
        eprintln!("chipwise-cam reuse: {id}");
    }
}
