//! Qualify a bottom silhouette for a vertical contour after stock roughing.
use super::{Frame, Tri, area, boundary, r, reversed, slice};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

pub(super) fn finish(
    mesh: &Value,
    triangles: &[Tri],
    frame: &Frame,
    faces: &HashMap<u64, &Value>,
    floor: f64,
    surface_error: f64,
) -> Result<Option<Value>, String> {
    let Some(ranges) = mesh["faces"].as_array() else {
        return Ok(None);
    };
    let triangles = frame.triangles(triangles);
    let Some(mut loops) = slice(triangles, ranges, floor + 0.05) else {
        return Ok(None);
    };
    let Some(index) =
        (0..loops.len()).max_by(|a, b| area(&loops[*a]).abs().total_cmp(&area(&loops[*b]).abs()))
    else {
        return Ok(None);
    };
    let mut outer = loops.swap_remove(index);
    if area(&outer) < 0. {
        outer = reversed(&outer);
    }
    // Establish that the lower outline encloses the entire projected target.
    // Half-plane checks include the mesh error and also refuse concave loops
    // where passing a vertices-only test could miss a triangle crossing a wall.
    let outside = |point: (f64, f64)| {
        outer.iter().any(|&(a, b, _)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            dx * (point.1 - a.1) - dy * (point.0 - a.0) < -(surface_error + 0.002) * dx.hypot(dy)
        })
    };
    if triangles.iter().flatten().any(|p| outside((p[0], p[1]))) {
        return Ok(None);
    }
    let target_faces: BTreeSet<_> = outer.iter().map(|segment| segment.2).collect();
    Ok(boundary(&outer, faces, frame, frame.rows)?.map(|outline| {
        json!({
            "kind":"wall_finish",
            "outer":outline,
            "floor_z":r(floor),
            "profile_stock_mm":(surface_error * 1000.).ceil() / 1000.,
            "needs_roughing":true,
            "target_faces":target_faces,
        })
    }))
}
