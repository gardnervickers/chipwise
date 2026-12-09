//! A digest of every toolpath the default job plans on each sample part.
//! Run it before and after a change that must leave toolpaths as they are,
//! and compare the lines it prints:
//!
//! ```sh
//! cargo nextest run -p chipwise-cam --run-ignored only --no-capture \
//!     -E 'binary(sample_toolpath_hashes)'
//! ```

use chipwise_cam::{Job, Planner, analyse_step};
use sha2::{Digest, Sha256};

#[path = "support/wavefront.rs"]
mod wavefront;

#[test]
#[ignore = "prints a digest of the default job's toolpaths on each sample"]
fn default_job_toolpath_digests() {
    for (name, step) in [
        (
            "bracket",
            &include_bytes!("../../../cam/samples/bracket.step")[..],
        ),
        (
            "manifold",
            include_bytes!("../../../cam/samples/manifold.step"),
        ),
        ("mold", include_bytes!("../../../cam/samples/mold.step")),
    ] {
        let part = analyse_step(step).unwrap();
        let start = std::time::Instant::now();
        let planned = Planner::default()
            .plan_preview_with_registry(
                &part,
                Planner::default()
                    .with_suggested_setups(&part, Job::default())
                    .unwrap(),
                wavefront::registry(),
            )
            .unwrap();
        let mut paths = 0;
        let mut all = Sha256::new();
        for program in &planned.programs {
            for path in &program.toolpaths {
                let bytes = serde_json::to_vec(path).unwrap();
                all.update(&bytes);
                paths += 1;
                eprintln!("toolpath {name} {} {:x}", path.op.0, Sha256::digest(&bytes));
            }
        }
        let statuses: Vec<String> = planned
            .operation_outcomes
            .iter()
            .map(|outcome| format!("{}={}", outcome["id"], outcome["status"]))
            .collect();
        eprintln!(
            "digest {name}: {paths} toolpaths {:x} in {:.1?}; {}",
            all.finalize(),
            start.elapsed(),
            statuses.join(" ")
        );
    }
}
