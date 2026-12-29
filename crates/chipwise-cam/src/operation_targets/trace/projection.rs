//! A projected stroke follows the unique tool-facing receiver. The depth
//! datum is the planning mesh, including its trims. Never sample across a
//! hole. Clip each whole directed line to triangles and walk the intervals.

use chipwise_geom::{Aabb3, Bvh, Point2, Point3, PointIn};
use serde_json::{Value, json};
use std::collections::BTreeSet;

use super::{GeometryChain, OperationTargets, SurfaceTargets};
use crate::engine::environment;

// Roundoff at shared vertices, in mm. Never tie a branch with the cut tolerance.
const JOIN: f64 = 1e-8;
const LIMIT: usize = 1_000_000;

pub(super) fn geometry(
    surface: &SurfaceTargets<'_>,
    targets: &OperationTargets,
    faces: &[u64],
    chains: &[GeometryChain],
    extension: f64,
) -> Result<Value, String> {
    if !chains.is_empty() && !targets.trace_guide.is_empty() {
        return Err(
            "Choose one trace guide source. Remove the picked chains or the XY guide.".into(),
        );
    }
    // Receiver and guide are separate geometry edits. Either may come
    // first. Store incomplete picks without producing a partial stroke.
    if faces.is_empty() || (chains.is_empty() && targets.trace_guide.len() < 2) {
        return Ok(
            json!({"projected":true,"target_faces":faces,"resolved_chains":chains,"trace_chains":[]}),
        );
    }
    let (frame, _) = environment::operation_frame(surface.setup)?;
    let chart = frame.inverse();
    let local = |p| chart.apply_point(PointIn::new(p)).into_inner();
    let model = |p| frame.apply_point(PointIn::new(p)).into_inner();
    let mesh = environment::part_mesh(surface.part)?;
    let bvh = Bvh::new(&mesh);
    let picked: BTreeSet<u64> = faces.iter().copied().collect();
    let bounds = Aabb3::from_points(mesh.vertices().iter().copied().map(local));
    let mut floor = f64::INFINITY;
    let mut strokes = Vec::new();
    let mut candidates = Vec::new();
    let mut visits = 0;
    let mut project = |chain: &GeometryChain, mut guide: Vec<[f64; 3]>| -> Result<(), String> {
        if !chain.closed && !chain.has_extensions() && extension > 0.0 {
            GeometryChain {
                start_extension: extension,
                end_extension: extension,
                ..Default::default()
            }
            .extend_ends(&mut guide)?;
        } else {
            chain.extend_ends(&mut guide)?;
        }
        if guide.len() < 2 || guide.iter().flatten().any(|v| !v.is_finite()) {
            return Err("A projected trace needs at least two finite XY points.".into());
        }
        let mut path = Vec::new();
        for (index, pair) in guide.windows(2).enumerate() {
            let [a, b] = [pair[0], pair[1]].map(|p| Point2::new(p[0], p[1]));
            let length = a.distance(b);
            if !length.is_finite() || length <= JOIN {
                return Err(format!(
                    "Trace segment {} collapses along the tool axis. Move a point or change the orientation.",
                    index + 1
                ));
            }
            // The four corners cover the complete projection in the part
            // frame, even at a locked rotary index.
            let range = Aabb3::from_points(
                [a, b]
                    .into_iter()
                    .flat_map(|p| [bounds.min.z, bounds.max.z].map(|z| model(p.extend(z)))),
            );
            let pad = Point3::splat(JOIN);
            candidates.clear();
            bvh.triangles_in_aabb(
                &Aabb3 {
                    min: range.min - pad,
                    max: range.max + pad,
                },
                &mut candidates,
            )
            .map_err(|e| e.to_string())?;
            let hits = candidates.iter().filter_map(|&i| {
                let face = u64::from(mesh.face_of()[i as usize].0);
                let triangle = mesh.triangle(i)?.map(local);
                clip(a, b, triangle, picked.contains(&face))
            });
            let profile = profile(hits, length).map_err(|reason| {
                format!(
                    "Trace stroke {}, segment {}: {reason}",
                    strokes.len() + 1,
                    index + 1
                )
            })?;
            for (t, z) in profile {
                let xy = if t == 1. { b } else { a.lerp(b, t) };
                let point = xy.extend(z);
                if t == 0.
                    && let Some(last) = path.last()
                {
                    if point.distance(*last) > JOIN {
                        return Err("The stroke changes sheets at a corner. Split it or pick a continuous receiver.".into());
                    }
                    continue;
                }
                visits += 1;
                if visits > LIMIT {
                    return Err(
                        "Too many projected trace points. Split the mark into shorter traces."
                            .into(),
                    );
                }
                floor = floor.min(z);
                path.push(point);
            }
        }
        let points: Vec<_> = path.into_iter().map(|p| model(p).to_array()).collect();
        strokes.push(json!({"edges":chain.edges, "model_points":points}));
        Ok(())
    };
    for chain in chains {
        let curve = surface.part.resolve_curve(chain)?;
        let xy = curve
            .points
            .iter()
            .map(|p| {
                local(Point3::from_array(*p))
                    .truncate()
                    .extend(0.)
                    .to_array()
            })
            .collect();
        project(chain, xy)?;
    }
    if !targets.trace_guide.is_empty() {
        let guide = &targets.trace_guide;
        let closed = guide.len() > 1 && guide.first() == guide.last();
        if closed && guide.len() < 4 {
            return Err("Use three distinct vertices before closing a trace guide.".into());
        }
        project(
            &GeometryChain {
                closed,
                ..Default::default()
            },
            guide.iter().map(|&[x, y]| [x, y, 0.]).collect(),
        )?;
    }
    Ok(json!({
        "trace_chains":strokes, "resolved_chains":chains,
        "target_faces":faces, "projected":true, "reach_floor_z":floor,
    }))
}

#[derive(Clone, Copy)]
struct Hit {
    start: f64,
    end: f64,
    z: f64,
    rise: f64,
    receiver: bool,
}

impl Hit {
    fn height(self, t: f64) -> f64 {
        self.z + t * self.rise
    }
}

/// The intersection of a line with a forward triangle is one interval.
/// The triangle's plane gives an affine height everywhere in it.
fn clip(a: Point2, b: Point2, triangle: [Point3; 3], receiver: bool) -> Option<Hit> {
    let [p, q, r] = triangle;
    let n = (q - p).cross(r - p);
    if n.z <= n.length() * 1e-12 {
        return None;
    }
    let (mut start, mut end) = (0f64, 1f64);
    for (u, v) in [(p, q), (q, r), (r, p)] {
        let edge = (v - u).truncate();
        let side = |x: Point2| {
            let d = edge.perp_dot(x - u.truncate());
            if d.abs() <= edge.length() * 1e-11 {
                0.
            } else {
                d
            }
        };
        let (da, db) = (side(a), side(b));
        if da < 0. && db < 0. {
            return None;
        }
        if da < 0. {
            start = start.max(da / (da - db));
        }
        if db < 0. {
            end = end.min(da / (da - db));
        }
        if start > end {
            return None;
        }
    }
    let z = p.z - n.truncate().dot(a - p.truncate()) / n.z;
    let rise = -n.truncate().dot(b - a) / n.z;
    Some(Hit {
        start,
        end,
        z,
        rise,
        receiver,
    })
}

fn profile(hits: impl Iterator<Item = Hit>, length: f64) -> Result<Vec<(f64, f64)>, &'static str> {
    const GAP: &str = "No continuous receiving face under the stroke. Check for an opening, select the adjoining face or split the guide.";
    const FOLD: &str = "Multiple receiving heights or a fold. Select one visible sheet or change the tool direction.";
    const HIDDEN: &str =
        "Another face hides the receiver. Pick the visible face or change the tool direction.";
    let (mut receivers, others): (Vec<_>, Vec<_>) = hits.partition(|h| h.receiver);
    receivers.sort_by(|a, b| a.start.total_cmp(&b.start).then(b.end.total_cmp(&a.end)));
    let epsilon = JOIN / length;
    let mut path = Vec::new();
    let mut covered = 0.;
    for &hit in &receivers {
        if hit.start > covered + epsilon {
            return Err(GAP);
        }
        if !hit.z.is_finite() || !hit.rise.is_finite() {
            return Err(FOLD);
        }
        if covered == 1. || (hit.end <= covered + epsilon && hit.end + epsilon < 1.) {
            continue;
        }
        if path.is_empty() {
            path.push((0., hit.height(0.)));
        }
        covered = if hit.end + epsilon >= 1. { 1. } else { hit.end };
        path.push((covered, hit.height(covered)));
    }
    if covered != 1. {
        return Err(GAP);
    }
    // A seam can intersect at a single vertex (including the first
    // endpoint), or coincide along a span. Check every receiver against
    // the complete profile, including any roundoff-sized slivers omitted
    // above and every breakpoint within an overlapping interval.
    for hit in receivers {
        if !agrees(&path, hit, |z, old| (z - old).abs() <= JOIN) {
            return Err(FOLD);
        }
    }
    for hit in others {
        if !agrees(&path, hit, |z, old| z <= old + JOIN) {
            return Err(HIDDEN);
        }
    }
    Ok(path)
}

/// Compare affine heights over the complete common domain, including
/// internal breakpoints of the already established piecewise linear path.
fn agrees(path: &[(f64, f64)], hit: Hit, check: impl Fn(f64, f64) -> bool) -> bool {
    let index = path
        .partition_point(|&(t, _)| t < hit.start)
        .saturating_sub(1);
    for pair in path[index..].windows(2) {
        let (a, za) = pair[0];
        let (b, zb) = pair[1];
        if a > hit.end {
            break;
        }
        for t in [a.max(hit.start), b.min(hit.end)] {
            if !check(hit.height(t), za + (zb - za) * ((t - a) / (b - a))) {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projected_trace_under_an_overhang_cannot_switch_to_the_upper_branch() {
        let line = |triangle: [Point3; 3], receiver| {
            clip(
                Point2::new(-2., 0.),
                Point2::new(2., 0.),
                triangle,
                receiver,
            )
        };
        // Two tool-facing wings of a fold and its returning, downward
        // face. Only a short interval near the middle has two branches.
        let triangle = |r: f64, z| {
            [
                Point3::new(-r, -1., z),
                Point3::new(r, -1., z),
                Point3::new(0., 1., z),
            ]
        };
        let mut underside = triangle(0.2, 1.);
        underside.reverse();
        assert!(line(underside, true).is_none());
        let lower = line(triangle(5., 0.), true).unwrap();
        let upper = line(triangle(0.2, 2.), true).unwrap();
        assert!(
            profile([lower, upper].into_iter(), 4.)
                .unwrap_err()
                .contains("fold")
        );
        let hidden = line(triangle(0.2, 2.), false).unwrap();
        assert!(
            profile([lower, hidden].into_iter(), 4.)
                .unwrap_err()
                .contains("hides")
        );
        assert!(profile([lower].into_iter(), 4.).is_ok());
    }

    #[test]
    fn projected_trace_checks_whole_intervals_and_does_not_join_sheets() {
        let span = |start, end, z| Hit {
            start,
            end,
            z,
            rise: 0.,
            receiver: true,
        };
        let left = span(0., 0.4, 0.);
        let right = span(0.4, 1., 0.);
        let run = |hits: Vec<_>| profile(hits.into_iter(), 12.);
        assert_eq!(
            run(vec![right, left, right]).unwrap(),
            vec![(0., 0.), (0.4, 0.), (1., 0.)]
        );
        assert!(
            run(vec![left, span(0.40001, 1., 0.)])
                .unwrap_err()
                .contains("opening")
        );
        for fold in [span(0., 0., 1.), span(0.35, 0.55, 0.1), span(0.9, 1., 1.)] {
            assert!(run(vec![left, right, fold]).unwrap_err().contains("fold"));
            assert!(
                run(vec![
                    left,
                    right,
                    Hit {
                        receiver: false,
                        ..fold
                    }
                ])
                .unwrap_err()
                .contains("hides")
            );
        }
        // The occluder's endpoints are both below the receiver. It hides
        // the valley only between them.
        let descent = Hit {
            rise: -1.,
            ..span(0., 0.5, 0.5)
        };
        let ascent = Hit {
            rise: 1.,
            ..span(0.5, 1., -0.5)
        };
        let cover = Hit {
            receiver: false,
            ..span(0., 1., 0.2)
        };
        assert!(
            run(vec![ascent, cover, descent])
                .unwrap_err()
                .contains("hides")
        );
    }
}
