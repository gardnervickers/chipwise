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

/// The job file for an uploaded STEP file, naming that upload as its part.
pub(crate) fn job_file_for(name: &str, step: &[u8]) -> Option<Value> {
    use sha2::{Digest, Sha256};
    let mut job = job_file(name)?;
    job["engine"]["step"] = serde_json::json!({
        "filename": name.rsplit('/').next().unwrap_or(name),
        "sha256": format!("{:x}", Sha256::digest(step)),
    });
    Some(job)
}

/// The workbench draft of a part's job file, or an empty job for a part
/// without one.
pub(crate) fn draft(name: &str) -> crate::draft::Draft {
    job_file(name).map_or_else(
        || crate::draft::Draft::new(name, ""),
        |file| crate::draft::read_draft(file).unwrap(),
    )
}

/// The workbench draft to open an uploaded STEP file with: its job file
/// naming that upload, or an empty job for a part without one.
pub(crate) fn draft_for(name: &str, step: &[u8]) -> crate::draft::Draft {
    use sha2::{Digest, Sha256};
    job_file_for(name, step).map_or_else(
        || crate::draft::Draft::new(name, &format!("{:x}", Sha256::digest(step))),
        |file| crate::draft::read_draft(file).unwrap(),
    )
}
