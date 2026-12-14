//! Build a populated document for tests of *existing* programs. New imports
//! must go through the ordinary multipart request without a document.
use chipwise::config::Draft;
use chipwise_cam::{Planner, analyse_step};
use serde_json::Value;

pub fn program(name: &str, bytes: &[u8], flip: bool) -> Option<Value> {
    let part = analyse_step(bytes).ok()?;
    Some(serde_json::to_value(draft(name, &part, flip)).unwrap())
}

pub fn draft(name: &str, part: &chipwise_cam::Part, flip: bool) -> Draft {
    let mut draft = Draft::new(name, &part.sha256);
    draft.settings["coolant"] = serde_json::json!("auto");
    let mut planner = Planner::default();
    if flip {
        draft.add_setup("top", None).unwrap();
        draft.add_setup("bottom", None).unwrap();
    }
    let job = planner
        .with_suggested_setups(part, draft.prepare(part).unwrap())
        .unwrap();
    let program = planner
        .outline(part, job, chipwise::plan::registry())
        .unwrap();
    draft.reconcile(&program);
    // These programs spot the holes that will actually be drilled. A
    // recess cut with an end mill has no pilot to spot, and the preceding
    // rougher may already have removed the centre of the recess.
    for setup in program.plan["setups"].as_array().unwrap() {
        let geometry = setup["operations"].as_array().unwrap();
        let drilled = geometry
            .iter()
            .filter(|row| {
                draft.engine.operations.iter().any(|op| {
                    op.kind == chipwise_cam::spec::OpKind::Holes
                        && row["id"] == op.id
                        && op
                            .calculated
                            .as_ref()
                            .is_some_and(|cut| cut["operation_kind"] == "drilling")
                })
            })
            .map(|row| &row["features"])
            .collect::<Vec<_>>();
        draft.engine.operations.retain(|op| {
            setup["id"] != op.setup
                || op.kind != chipwise_cam::spec::OpKind::Spot
                || geometry
                    .iter()
                    .any(|row| row["id"] == op.id && drilled.contains(&&row["features"]))
        });
    }
    pin_tools(&mut draft.engine);
    draft
}

/// Choose once when building the fixture. A saved job must make sense
/// without rerunning the test generator in the receiving process.
pub fn pin_tools(job: &mut chipwise_cam::Job) {
    for setup in &mut job.setups {
        setup.fixture_program = false;
    }
    for operation in &mut job.operations {
        if let Some(tool) = operation
            .calculated
            .as_ref()
            .and_then(|cut| cut["tool"].as_str())
        {
            operation.overrides.insert("tool".to_owned(), tool.into());
        }
    }
}
