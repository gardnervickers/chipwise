//! An authored setup for the 40 × 30 pocket coupon.
use chipwise::{
    Job,
    job::{OperationTargets, Setup},
};

pub fn top_up() -> Job {
    let mut job = Job::default();
    let setup = Setup::default();
    let id = setup.id.clone();
    job.setups.push(setup);
    let cutter = || {
        [("tool".to_owned(), serde_json::json!("em8"))]
            .into_iter()
            .collect()
    };
    let face = job
        .add_operation("facing", &id, Default::default(), None, cutter())
        .unwrap();
    job.add_operation(
        "roughing",
        &id,
        OperationTargets {
            faces: vec![14],
            ..Default::default()
        },
        Some(&face),
        cutter(),
    )
    .unwrap();
    // The replay report includes operation IDs. Independent builds of this
    // document describe the same authored operations on every worker count.
    for (op, id) in job.operations.iter_mut().zip([
        "93cf319e-33b3-4269-9daf-91de1d76a12b",
        "d1f18186-3752-471f-a1ec-89186980eaae",
    ]) {
        op.id = id.to_owned();
    }
    job
}
