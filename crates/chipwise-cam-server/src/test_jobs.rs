//! The job files checked in for the parts tests open. A new part's job is
//! empty: a test that plans toolpaths on a part opens it with its job file,
//! `jobs/<part>.chipwise.json` beside the part's STEP file.

use serde_json::Value;

/// The job file for a STEP file name, if the part has one.
pub(crate) fn job_file(name: &str) -> Option<Value> {
    let name = name.rsplit('/').next().unwrap_or(name);
    let part = match name.trim_end_matches(".step") {
        "test-cube" | "cube" => "cube-mm",
        part => part,
    };
    let cam = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam");
    ["samples", "fixtures", "fixtures/coupons", "fixtures/step-units"]
        .iter()
        .find_map(|dir| std::fs::read(cam.join(format!("{dir}/jobs/{part}.chipwise.json"))).ok())
        .map(|bytes| serde_json::from_slice(&bytes).unwrap())
}

/// A sample's job file.
pub(crate) fn sample_job(name: &str) -> Value {
    job_file(name).unwrap_or_else(|| panic!("{name} has no job file"))
}
