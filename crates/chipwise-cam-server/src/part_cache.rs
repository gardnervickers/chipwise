//! Workspace copies of STEP recognition and the corresponding model-space mesh.

use std::{fs, io, path::Path};

use chipwise_cam::{Bounds, Part};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::write_atomic;

// Bump when STEP recognition or tessellation changes incompatibly.
const DIRECTORY: &str = ".chipwise-cache/parts-v1";
const BUILD: &str = env!("CHIPWISE_CAM_BUILD_FINGERPRINT");

#[derive(Deserialize)]
struct CachedPart {
    build: String,
    sha256: String,
    bbox: Bounds,
    analysis: Value,
    mesh: Value,
}

#[derive(Serialize)]
struct CachedPartRef<'a> {
    build: &'static str,
    sha256: &'a str,
    bbox: Bounds,
    analysis: &'a Value,
    mesh: &'a Value,
}

pub(crate) fn load(workspace: &Path, sha: &str, source: &[u8]) -> Option<Part> {
    let bytes = fs::read(workspace.join(DIRECTORY).join(format!("{sha}.json"))).ok()?;
    let CachedPart {
        build,
        sha256,
        bbox,
        analysis,
        mesh,
    } = serde_json::from_slice(&bytes).ok()?;
    if build != BUILD
        || sha256 != sha
        || !["faces", "features"]
            .iter()
            .all(|key| analysis[*key].is_array())
        || !["positions", "indices", "faces", "edges"]
            .iter()
            .all(|key| mesh[*key].is_array())
    {
        return None;
    }
    Some(Part {
        chamfer_surface: Some(chipwise_cam::ChamferSurface::new(std::sync::Arc::new(
            source.to_vec(),
        ))),
        sha256,
        bbox,
        analysis,
        mesh,
    })
}

pub(crate) fn save(workspace: &Path, part: &Part) -> io::Result<()> {
    let directory = workspace.join(DIRECTORY);
    fs::create_dir_all(&directory)?;
    let bytes = serde_json::to_vec(&CachedPartRef {
        build: BUILD,
        sha256: &part.sha256,
        bbox: part.bbox,
        analysis: &part.analysis,
        mesh: &part.mesh,
    })?;
    write_atomic(&directory.join(format!("{}.json", part.sha256)), &bytes)
}
