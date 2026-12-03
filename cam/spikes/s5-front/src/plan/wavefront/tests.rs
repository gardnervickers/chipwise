use std::{fs::File, io::BufReader, path::Path};

use super::{COMPONENT_ITERATION_LIMIT, REPEATED_LEVEL_TOLERANCE, TrialLevels};
use crate::{
    plan::{FrontMode, plan_with_fronts},
    section::Level,
};

#[test]
fn wavefront_rejects_repeated_levels_at_the_same_ceiling() {
    let mut levels = TrialLevels::default();
    assert!(levels.insert(0.33, false));
    assert!(!levels.insert(0.33 + REPEATED_LEVEL_TOLERANCE * 0.5, false));
    assert!(levels.insert(0.165, false));
    assert!(levels.insert(0.165, true));
    assert!(!levels.insert(0.165, true));
}

#[test]
#[ignore = "requires frozen section dumps under target/s5"]
fn wavefront_returns_on_bracket_and_manifold_deep_sections() {
    let dumps = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/s5");
    let mode = FrontMode {
        wavefront: true,
        ..FrontMode::default()
    };
    for (sample, level) in [("bracket", 6), ("manifold", 5), ("manifold", 6)] {
        let file = dumps.join(sample).join(format!("level-{level}.json"));
        let input: Level = serde_json::from_reader(BufReader::new(
            File::open(&file).expect("open the frozen section dump"),
        ))
        .expect("parse the frozen section dump");
        let plan = plan_with_fronts(&input, mode).expect("wavefront returns a plan");
        assert!(!plan.after_path.is_empty(), "{sample} L{level}");
        let stats = plan.wavefront.expect("the wavefront planner ran");
        assert!(stats.solves > 0, "{sample} L{level}");
        assert!(
            stats.max_component_iterations <= COMPONENT_ITERATION_LIMIT + 1,
            "{sample} L{level}"
        );
    }
}
