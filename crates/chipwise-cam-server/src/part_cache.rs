//! Workspace copies of STEP recognition and the corresponding model-space mesh.

use std::{fs, io, path::Path};

use chipwise_cam::{Bounds, Part};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::write_atomic;

// Bump when STEP recognition or tessellation changes incompatibly.
const DIRECTORY: &str = ".chipwise-cache/parts-v3";
const BUILD: &str = env!("CHIPWISE_CAM_BUILD_FINGERPRINT");

#[derive(Deserialize)]
struct CachedPart {
    build: String,
    sha256: String,
    bbox: Bounds,
    analysis: Value,
    mesh: Value,
    mesh_limit_mm: Option<f64>,
}

#[derive(Serialize)]
struct CachedPartRef<'a> {
    build: &'static str,
    sha256: &'a str,
    bbox: Bounds,
    analysis: &'a Value,
    mesh: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    mesh_limit_mm: Option<f64>,
}

/// The part cached under a key that includes the source, product and mesh limit.
pub(crate) fn load(
    workspace: &Path,
    key: &str,
    sha: &str,
    product: Option<usize>,
    mesh_limit: Option<f64>,
    source: &[u8],
) -> Option<Part> {
    let bytes = fs::read(workspace.join(DIRECTORY).join(format!("{key}.json"))).ok()?;
    let CachedPart {
        build,
        sha256,
        bbox,
        analysis,
        mesh,
        mesh_limit_mm,
    } = serde_json::from_slice(&bytes).ok()?;
    if build != BUILD
        || sha256 != sha
        || product.is_some_and(|product| analysis["product"].as_u64() != Some(product as u64))
        || mesh_limit_mm != mesh_limit
    {
        return None;
    }
    Part::from_cached_import_with_mesh_limit(
        std::sync::Arc::new(source.to_vec()),
        sha256,
        bbox,
        analysis,
        mesh,
        mesh_limit_mm,
    )
    .ok()
}

pub(crate) fn save(workspace: &Path, key: &str, part: &Part) -> io::Result<()> {
    let directory = workspace.join(DIRECTORY);
    fs::create_dir_all(&directory)?;
    let bytes = serde_json::to_vec(&CachedPartRef {
        build: BUILD,
        sha256: &part.sha256,
        bbox: part.bbox,
        analysis: &part.analysis,
        mesh: &part.mesh,
        mesh_limit_mm: part.mesh_limit_mm(),
    })?;
    write_atomic(&directory.join(format!("{key}.json")), &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PLATE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/drilled-plate.step");

    #[test]
    fn cached_import_rebuilds_checked_topology_and_host_refs() {
        let workspace = tempfile::tempdir().unwrap();
        let mut part = chipwise_cam::analyse_step(PLATE).unwrap();
        let ids = (0..part.mesh["faces"].as_array().unwrap().len())
            .map(|slot| format!("host-{slot}"))
            .collect();
        part.set_host_face_ids(ids).unwrap();
        let sha = &part.sha256;
        let slot = (0..part.mesh["faces"].as_array().unwrap().len())
            .find(|&slot| part.face_reference(slot).is_some())
            .unwrap();
        let edge = (0..part.mesh["edges"].as_array().unwrap().len())
            .find(|&slot| part.edge_reference(slot).is_some())
            .unwrap();
        save(workspace.path(), sha, &part).unwrap();
        let cached = load(workspace.path(), sha, sha, Some(0), None, PLATE).unwrap();
        assert_eq!(cached.face_reference(slot), part.face_reference(slot));
        assert_eq!(cached.edge_reference(edge), part.edge_reference(edge));
        let original = chipwise_cam::engine::environment::part_mesh(&part).unwrap();
        let restored = chipwise_cam::engine::environment::part_mesh(&cached).unwrap();
        assert_eq!(original.triangles(), restored.triangles());
        assert_eq!(original.face_of(), restored.face_of());
        assert!(load(workspace.path(), sha, sha, Some(1), None, PLATE).is_none());
    }

    #[test]
    fn mesh_precision_cache_rejects_a_renamed_variant_and_coarse_geometry() {
        let workspace = tempfile::tempdir().unwrap();
        let fine = chipwise_cam::analyse_step_with_mesh_limit(PLATE, 0.002).unwrap();
        let sha = &fine.sha256;
        let key = format!("{sha}.fine");
        save(workspace.path(), &key, &fine).unwrap();
        let cached = load(workspace.path(), &key, sha, None, Some(0.002), PLATE).unwrap();
        assert_eq!(cached.geometry_key(), fine.geometry_key());
        assert_eq!(cached.mesh_limit_mm(), Some(0.002));
        for wrong in [None, Some(0.003), Some(0.001)] {
            assert!(load(workspace.path(), &key, sha, None, wrong, PLATE).is_none());
        }
        let path = workspace.path().join(DIRECTORY).join(format!("{key}.json"));
        let part = chipwise_cam::analyse_step(PLATE).unwrap();
        assert!(part.mesh["deflection_mm"].as_f64().unwrap() > 0.002);
        save(workspace.path(), &key, &part).unwrap();
        let mut mislabeled: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        mislabeled["mesh_limit_mm"] = json!(0.002);
        fs::write(&path, serde_json::to_vec(&mislabeled).unwrap()).unwrap();
        assert!(load(workspace.path(), &key, sha, None, Some(0.002), PLATE).is_none());

        // Former ordinary entries omitted limit metadata. A superseded
        // explicit entry stored it in the mesh and must be reimported.
        mislabeled.as_object_mut().unwrap().remove("mesh_limit_mm");
        mislabeled["mesh"]["mesh_limit_mm"] = json!(0.002);
        fs::write(path, serde_json::to_vec(&mislabeled).unwrap()).unwrap();
        assert!(load(workspace.path(), &key, sha, None, None, PLATE).is_none());
    }

    #[test]
    fn structurally_invalid_import_caches_are_misses() {
        let workspace = tempfile::tempdir().unwrap();
        let part = chipwise_cam::analyse_step(PLATE).unwrap();
        let sha = &part.sha256;
        save(workspace.path(), sha, &part).unwrap();
        let path = workspace.path().join(DIRECTORY).join(format!("{sha}.json"));
        let original: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();

        for (section, record, slot, bad) in [
            ("mesh", "indices", 0, json!(u32::MAX)),
            ("mesh", "faces", 0, json!([1, 2])),
            ("mesh", "edge_face_ids", 0, json!([u32::MAX])),
            (
                "analysis",
                "features",
                0,
                json!({"id":"bad","family":"holes","faces":[u32::MAX]}),
            ),
            (
                "analysis",
                "faces",
                0,
                original["analysis"]["faces"][1].clone(),
            ),
        ] {
            let mut cache = original.clone();
            cache[section][record][slot] = bad;
            fs::write(&path, serde_json::to_vec(&cache).unwrap()).unwrap();
            assert!(
                load(workspace.path(), sha, sha, None, None, PLATE).is_none(),
                "{section}.{record}"
            );
        }
        let mut no_identity = original.clone();
        no_identity["analysis"]
            .as_object_mut()
            .unwrap()
            .remove("geometry_identity");
        fs::write(&path, serde_json::to_vec(&no_identity).unwrap()).unwrap();
        assert!(load(workspace.path(), sha, sha, None, None, PLATE).is_none());

        let mut duplicated = original;
        let identities = duplicated["analysis"]["geometry_identity"]["faces"]
            .as_array_mut()
            .unwrap();
        let entity = identities[0].clone();
        assert!(!entity.is_null());
        identities[1] = entity;
        fs::write(&path, serde_json::to_vec(&duplicated).unwrap()).unwrap();
        assert!(load(workspace.path(), sha, sha, None, None, PLATE).is_none());
    }
}
