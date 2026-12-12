//! STEP tessellation shared by the planner, display and body selection.

use serde_json::{Value, json};
use specify_core::{mesh, part::LoadedPart, triangulate::FaceMesh};

/// Mesh faces together. Haecceity takes the same samples of a B-rep
/// edge on every incident face, including both uses of a periodic seam.
/// Sampling faces separately loses that correspondence, and proximity
/// alone cannot distinguish a T-junction from two nearby trims.
pub(crate) fn mesh(loaded: &LoadedPart, deflection: f64) -> Result<Value, String> {
    let mut faces = loaded.part.mesh(deflection, mesh::ANGULAR_DEFLECTION);
    // A folded sliver omitted by the kernel leaves a hole inside a face.
    // Retry once at half the chord deviation and a smaller normal turn.
    // Rebuild the entire edge discretization, accepting the retry only
    // when every face succeeds without folds or a refinement limit.
    if faces.iter().flatten().any(|f| f.folded_dropped.0 > 0) {
        let finer = loaded
            .part
            .mesh(0.5 * deflection, 0.75 * mesh::ANGULAR_DEFLECTION);
        if finer.iter().all(|result| {
            result.as_ref().is_ok_and(|face| {
                face.converged && face.folded_dropped.0 == 0 && !face.triangles.is_empty()
            })
        }) {
            faces = finer;
        }
    }
    if faces.len() != loaded.binding.face_count {
        return Err("STEP mesh does not match the imported face slots".into());
    }
    let mut faces = faces.into_iter();
    let mut positions = Vec::new();
    // Keep specify-core's face ranges, missing slots, binding and display
    // edge IDs. It writes faces in slot order and skips empty triangulations.
    let mut mesh = mesh::mesh_with(loaded, |slot, _| {
        let face = faces
            .next()
            .ok_or("missing STEP face")?
            .map_err(|e| e.reason)?;
        if loaded.unresolved_faces.contains(&slot) || loaded.part.unresolved_faces().contains(&slot)
        {
            return Err("its surface did not resolve".into());
        }
        if !face.triangles.is_empty() {
            positions.extend(face.points.iter().flatten().copied());
        }
        Ok(FaceMesh {
            points: face.points,
            uv: face.uv,
            triangles: face.triangles,
            converged: face.converged,
            folded_dropped: face.folded_dropped,
        })
    });
    // Four-decimal display rounding merges distinct samples near a pole,
    // giving a single edge more than two incident triangles after the
    // planner's exact weld. Keep the kernel coordinates for all consumers.
    mesh["positions"] = json!(positions);
    // Keep the requested upper bound used by clearance checks.
    mesh["deflection_mm"] = json!(deflection);
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BORE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/split-bore.step");

    fn assert_closed(step: &[u8]) {
        let part = crate::analyse_step(step).unwrap();
        assert_eq!(part.mesh["missing"], json!([]));
        let mesh = part.model.as_ref().unwrap().prepared_mesh(false).unwrap();
        // Every welded edge has exactly two opposite incident sides.
        assert!(mesh.is_closed());
        for face in mesh.faces() {
            assert!(!mesh.face_triangle_ranges(face.id).is_empty());
        }
    }

    #[test]
    fn split_bore_shares_its_rim_with_the_adjoining_planes() {
        assert_closed(BORE);
    }

    #[test]
    fn periodic_dish_keeps_distinct_samples_near_the_pole() {
        assert_closed(include_bytes!("../../../cam/fixtures/coupons/dish.step"));
    }

    #[test]
    fn unresolved_face_keeps_its_slot_without_a_filler_patch() {
        let mut loaded = specify_core::part::load_bytes("bore.step", BORE.to_vec()).unwrap();
        loaded.unresolved_faces.push(1);
        let mesh = mesh(&loaded, 0.04).unwrap();
        assert_eq!(mesh["missing"], json!([1]));
        let ranges: Vec<[usize; 2]> = serde_json::from_value(mesh["faces"].clone()).unwrap();
        assert_eq!(ranges.len(), loaded.binding.face_count);
        assert_eq!(ranges[1], [ranges[0][1], 0]);
        assert_eq!(ranges[2][0], ranges[0][1]);
        let n = mesh["positions"].as_array().unwrap().len() / 3;
        let indices: Vec<usize> = serde_json::from_value(mesh["indices"].clone()).unwrap();
        assert_eq!(indices.iter().max(), Some(&(n - 1)));
    }
}
