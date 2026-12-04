//! Replay already-linked flow moves through the pinned native adapter.

use std::path::Path;

use serde::Deserialize;

use crate::{
    clearance::ClearedColumns,
    section::{Level, PathPoint},
    tolerance::POSTED_TOLERANCE_MM,
};

#[derive(Deserialize)]
pub(super) struct Receipt {
    pub(super) after_path: Vec<PathPoint>,
    pub(super) plan_wall_ms: f64,
    pub(super) link_wall_ms: f64,
    depth: f64,
    tool_radius: f64,
    stepover: f64,
    max_engagement_rad: f64,
    link_checks: Option<Checks>,
}

#[derive(Deserialize)]
struct Checks {
    omitted_cut_chords: usize,
    omitted_entry_chords: usize,
    uncertified_chords: Vec<usize>,
}

impl Receipt {
    pub(super) fn read(directory: &Path, level: &Level) -> Result<Self, String> {
        let path = crate::after_file(directory, level.level);
        let receipt: Self = crate::read_json(&path).map_err(|error| error.to_string())?;
        for (name, live, recorded) in [
            ("depth", level.depth, receipt.depth),
            ("radius", level.tool_radius, receipt.tool_radius),
            ("stepover", level.stepover, receipt.stepover),
            (
                "engagement aim",
                level.max_engagement_rad,
                receipt.max_engagement_rad,
            ),
        ] {
            if (live - recorded).abs() > POSTED_TOLERANCE_MM {
                return Err(format!(
                    "Level {} {name} differs across live and dump inputs: {live} vs {recorded}",
                    level.level
                ));
            }
        }
        let checks = receipt
            .link_checks
            .as_ref()
            .ok_or_else(|| format!("Level {} is missing its S5 link receipt", level.level))?;
        if checks.omitted_cut_chords > 0
            || checks.omitted_entry_chords > 0
            || !checks.uncertified_chords.is_empty()
        {
            return Err(format!(
                "Level {} is missing linked source motion",
                level.level
            ));
        }
        level.validate(&receipt.after_path).map_err(str::to_owned)?;
        Ok(receipt)
    }

    pub(super) fn commit_sweeps(&self, stock: &mut ClearedColumns) {
        for pair in self.after_path.windows(2) {
            if pair[1].kind.is_cut_pass() || pair[1].kind.is_entry() {
                stock.stamp(pair[0], pair[1]);
            }
        }
    }
}
