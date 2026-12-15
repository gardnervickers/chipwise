//! Recognize straight extrusions once, while the STEP support and trim curves
//! are available. Only the trimmed axial span is needed in subsequent setups.

use super::{Frame, v3};
use haecceity::{
    brep::{Edge, Face},
    geom::{Curve, Surface, V3, cross, dist, dot, norm, sub, unit},
    nurbs::NurbsSurface,
};
use serde_json::{Value, json};
use specify_core::part::LoadedPart;

// Roundoff in imported control points, independent of the finishing tolerance.
const EPS: f64 = 1e-9;

pub(super) fn vertical_span(face: &Value, frame: &Frame) -> Option<(f64, f64)> {
    let [a, b] = face.get("extrusion_span")?.as_array()?.as_slice() else {
        return None;
    };
    let [a, b] = [v3(a).ok()?, v3(b).ok()?].map(|p| frame.point(p));
    (chipwise_trig::hypot(a[0] - b[0], a[1] - b[1]) <= EPS && (a[2] - b[2]).abs() > EPS)
        .then_some((a[2].min(b[2]), a[2].max(b[2])))
}

pub(crate) fn recognize(loaded: &LoadedPart, analysis: &mut Value) {
    let part = &loaded.part;
    for data in analysis["faces"].as_array_mut().into_iter().flatten() {
        let Some(i) = data["id"].as_u64().map(|id| id as usize) else {
            continue;
        };
        if data["kind"] == "other"
            && let Some(face) = part.faces.get(i)
            && !loaded.unresolved_faces.contains(&i)
            && !part.unresolved_faces().contains(&i)
            && let Some(span) = trimmed_span(face, |e| {
                if loaded.unresolved_edges.contains(&e) || part.unresolved_edges().contains(&e) {
                    return None;
                }
                part.edges.get(e)
            })
        {
            data["extrusion_span"] = json!(span);
        }
    }
}

/// With equal weights in each pair, the rational denominator is independent
/// of the linear parameter. Translating every pole by the same vector then
/// translates the entire curve, including between tessellation samples.
fn translation(s: &NurbsSurface) -> Option<V3> {
    let p = &s.control_points;
    let along_u = s.degree_u == 1 && p.len() == 2;
    let along_v = s.degree_v == 1 && p[0].len() == 2;
    if along_u == along_v {
        return None;
    }
    let index = |i, j| if along_u { (j, i) } else { (i, j) };
    let (a, b) = index(0, 1);
    let shift = sub(p[a][b], p[0][0]);
    let axis = unit(shift)?;
    let count = if along_u { p[0].len() } else { p.len() };
    for i in 0..count {
        let (a, b) = index(i, 0);
        let (c, d) = index(i, 1);
        let w = s.weights[a][b];
        if !(w.is_finite()
            && w > 0.0
            && w == s.weights[c][d]
            && dist(sub(p[c][d], p[a][b]), shift) <= EPS
            && dot(sub(p[a][b], p[0][0]), axis).abs() <= EPS)
        {
            return None;
        }
    }
    Some(shift)
}

/// One strip between two level rims, joined by straight generators. A
/// periodic seam may be used twice. A hole, notch or sloping trim disqualifies
/// the band even if the untrimmed surface is a perfect extrusion.
fn trimmed_span<'a>(face: &Face, edge: impl Fn(usize) -> Option<&'a Edge>) -> Option<[V3; 2]> {
    let Surface::Freeform { surface, .. } = &face.surface else {
        return None;
    };
    let [wire] = face.loops.as_slice() else {
        return None;
    };
    let shift = translation(surface)?;
    let axis = unit(shift)?;
    let base = surface.control_points[0][0];
    let height = |p| dot(sub(p, base), axis);
    let mut edges = Vec::with_capacity(wire.edges.len());
    for &(id, forward) in &wire.edges {
        let e = edge(id)?;
        let a = (e.vertices.0, e.start);
        let b = (e.vertices.1, e.end);
        let (start, end) = if forward { (a, b) } else { (b, a) };
        if !(-EPS..=norm(shift) + EPS).contains(&height(start.1)) {
            return None;
        }
        edges.push((&e.curve, start, end));
    }
    // Start on a transition, even when the wire starts halfway along a
    // split generator. The two uses of a periodic seam have opposite senses.
    let mut first = None;
    for (i, &(curve, _, end)) in edges.iter().enumerate() {
        let j = (i + 1) % edges.len();
        let (next, start, _) = edges[j];
        if end != start {
            return None;
        }
        if matches!((curve, next), (Curve::Line { .. }, Curve::Nurbs(_))) {
            first = Some(j);
        }
    }
    edges.rotate_left(first?);
    let mut runs = edges
        .chunk_by(|a, b| matches!(a.0, Curve::Line { .. }) == matches!(b.0, Curve::Line { .. }));
    let mut previous = None;
    let mut span = None;
    for _ in 0..2 {
        let rim = runs.next()?;
        let (_, (_, start), _) = rim[0];
        let level = height(start);
        for &(curve, _, (_, end)) in rim {
            let Curve::Nurbs(c) = curve else { return None };
            if !c.weights().iter().all(|&w| w.is_finite() && w > 0.)
                || !c
                    .control_points()
                    .iter()
                    .chain([&end])
                    .all(|&p| (height(p) - level).abs() <= EPS)
            {
                return None;
            }
        }
        let side = runs.next()?;
        let (_, (_, a), _) = side[0];
        let &(_, _, (_, b)) = side.last()?;
        let sign = (height(b) - height(a)).signum();
        if previous == Some(sign) {
            return None;
        }
        previous = Some(sign);
        for &(curve, (_, start), (_, end)) in side {
            let Curve::Line { origin, dir } = curve else {
                return None;
            };
            if !(norm(cross(unit(*dir)?, axis)) <= EPS
                && norm(cross(sub(*origin, a), axis)) <= EPS
                && norm(cross(sub(end, a), axis)) <= EPS
                && sign * (height(end) - height(start)) > EPS)
            {
                return None;
            }
        }
        if sign < 0. {
            span = Some([b, a]);
        }
    }
    if runs.next().is_some() {
        return None;
    }
    span
}

#[cfg(test)]
mod tests {
    use super::*;
    use haecceity::{brep::Loop, nurbs::NurbsCurve};

    // A rational quarter-circle along V, translated along part X by U.
    // Unlike a wrapped island, the strip has two different generators.
    fn strip() -> (Face, Vec<Edge>) {
        let poles = |x| vec![[x, 4., 0.], [x, 4., 4.], [x, 0., 4.]];
        let weights = vec![1., std::f64::consts::FRAC_1_SQRT_2, 1.];
        let knots = vec![0., 0., 0., 1., 1., 1.];
        let surface = NurbsSurface::new(
            1,
            2,
            vec![poles(10.), poles(20.)],
            vec![weights.clone(); 2],
            vec![0., 0., 1., 1.],
            knots.clone(),
        )
        .unwrap();
        let face = Face {
            surface: Surface::Freeform {
                kind: "spline",
                surface: Box::new(surface),
            },
            reversed: false,
            loops: vec![Loop {
                edges: vec![(0, true), (1, true), (2, false), (3, false)],
                vertex: None,
            }],
            solid: Some(0),
            pcurves: vec![],
        };
        let rim =
            |x| Curve::Nurbs(NurbsCurve::new(2, poles(x), weights.clone(), knots.clone()).unwrap());
        let vertices = [poles(12.)[0], poles(12.)[2], poles(18.)[2], poles(18.)[0]];
        let generator = |i: usize| Curve::Line {
            origin: vertices[i],
            dir: [1., 0., 0.],
        };
        let edge = |a: usize, b: usize, curve| Edge {
            start: vertices[a],
            end: vertices[b],
            vertices: (a, b),
            same_sense: true,
            samples: vec![],
            curve,
        };
        let edges = vec![
            edge(0, 1, rim(12.)),
            edge(1, 2, generator(1)),
            edge(3, 2, rim(18.)),
            edge(0, 3, generator(0)),
        ];
        (face, edges)
    }

    #[test]
    fn a_rational_strip_uses_trim_levels_and_refuses_internal_draft_and_weight_changes() {
        let (mut face, edges) = strip();
        let span = |face: &Face| trimmed_span(face, |i| edges.get(i));
        assert_eq!(span(&face), Some([[12., 4., 0.], [18., 4., 0.]]));
        let Surface::Freeform { surface, .. } = &mut face.surface else {
            unreachable!()
        };
        surface.control_points[1][1][1] += 1e-6;
        assert!(span(&face).is_none());
        let (mut face, _) = strip();
        let Surface::Freeform { surface, .. } = &mut face.surface else {
            unreachable!()
        };
        surface.weights[1][1] += 1e-6;
        assert!(span(&face).is_none());
    }

    #[test]
    fn incomplete_or_sloped_trims_never_inherit_the_support_span() {
        let (mut face, mut edges) = strip();
        assert!(trimmed_span(&face, |i| (i != 2).then(|| &edges[i])).is_none());
        face.loops.push(Loop {
            edges: vec![(4, true)],
            vertex: None,
        });
        assert!(trimmed_span(&face, |i| edges.get(i)).is_none());
        face.loops.pop();
        let Curve::Nurbs(rim) = &edges[0].curve else {
            unreachable!()
        };
        let mut p = rim.control_points().to_vec();
        p[1][0] += 0.00001;
        edges[0].curve =
            Curve::Nurbs(NurbsCurve::new(2, p, vec![1.; 3], vec![0., 0., 0., 1., 1., 1.]).unwrap());
        assert!(trimmed_span(&face, |i| edges.get(i)).is_none());
    }

    #[test]
    fn split_rims_and_generators_keep_one_span_from_any_start_but_not_across_a_notch() {
        let (mut face, mut edges) = strip();
        let original = trimmed_span(&face, |i| edges.get(i)).unwrap();
        let wire = &mut face.loops[0].edges;
        for (id, forward) in std::mem::take(wire) {
            let mut tail = edges[id].clone();
            let middle = match &tail.curve {
                Curve::Nurbs(c) => c.value(0.5),
                _ => [15., tail.start[1], tail.start[2]],
            };
            let split = edges.len();
            edges[id].vertices.1 = split;
            edges[id].end = middle;
            tail.vertices.0 = split;
            tail.start = middle;
            edges.push(tail);
            if forward {
                wire.extend([(id, true), (split, true)]);
            } else {
                wire.extend([(split, false), (id, false)]);
            }
        }
        for _ in 0..8 {
            assert_eq!(trimmed_span(&face, |i| edges.get(i)), Some(original));
            face.loops[0].edges.rotate_left(1);
        }

        // Interrupt the lower rim with a step up to X13 and back. Every
        // individual edge is still level or axial and the wire still closes.
        let Curve::Nurbs(c) = &edges[0].curve else {
            unreachable!()
        };
        let p = c.value(0.25);
        let q = c.value(0.75);
        let raised = Curve::Nurbs(
            NurbsCurve::new(
                2,
                c.control_points()
                    .iter()
                    .map(|&[_, y, z]| [13., y, z])
                    .collect(),
                c.weights().to_vec(),
                c.knots().to_vec(),
            )
            .unwrap(),
        );
        let mut right = edges[4].clone();
        edges[0].end = p;
        edges[0].vertices.1 = 8;
        right.start = q;
        right.vertices.0 = 11;
        let rise = |start: V3, vertices| Edge {
            curve: Curve::Line {
                origin: start,
                dir: [1., 0., 0.],
            },
            start,
            end: [13., start[1], start[2]],
            vertices,
            same_sense: true,
            samples: vec![],
        };
        let up = rise(p, (8, 9));
        let down = rise(q, (11, 10));
        let ledge = Edge {
            curve: raised,
            start: up.end,
            end: down.end,
            vertices: (9, 10),
            same_sense: true,
            samples: vec![],
        };
        edges.extend([up, ledge, down, right]);
        face.loops[0]
            .edges
            .splice(1..2, [(8, true), (9, true), (10, false), (11, true)]);
        assert!(trimmed_span(&face, |i| edges.get(i)).is_none());
    }
}
