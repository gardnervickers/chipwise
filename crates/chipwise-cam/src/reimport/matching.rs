//! Importer identity is local to one product of one STEP. Across exports,
//! require a one-to-one correspondence, independent of enumeration order.
use super::*;
use std::collections::BTreeSet;

use super::trim::{Curve, Trim, curves, translated};

type Point = [f64; 3];
type Slots = BTreeMap<usize, usize>;

fn dot(a: Point, b: Point) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

pub(super) enum Change {
    Shift(Point),
    Resize,
}

// Reserve stationary matches first. Among remaining copies, proximity is
// not identity: even a strictly closest copy can be a different pocket.
pub(super) fn pair<T>(
    before: &BTreeMap<usize, T>,
    after: &BTreeMap<usize, T>,
    compare: impl Fn(&T, &T) -> Option<Change>,
    kept: &mut Slots,
    moved: &mut BTreeMap<usize, Point>,
) -> BTreeSet<usize> {
    let mut resized = BTreeSet::new();
    let mut taken: BTreeSet<_> = kept.values().copied().collect();
    let mut considered = BTreeSet::new();
    for stationary in [true, false] {
        if kept.len() == before.len() {
            break;
        }
        let mut forward = BTreeMap::new();
        let mut reverse = BTreeMap::new();
        for (&id, old) in before {
            if kept.contains_key(&id) || considered.contains(&id) {
                continue;
            }
            for (&slot, new) in after {
                if taken.contains(&slot) {
                    continue;
                }
                if let Some(change) = compare(old, new)
                    && matches!(change,Change::Shift(by) if distance(by,[0.;3])<=SAME) == stationary
                {
                    forward
                        .entry(id)
                        .and_modify(|v| *v = None)
                        .or_insert(Some((slot, change)));
                    reverse
                        .entry(slot)
                        .and_modify(|v| *v = false)
                        .or_insert(true);
                }
            }
        }
        // Do not break an ambiguous stationary tie by matching a more
        // distant copy at the next stage, in either direction.
        considered.extend(forward.keys().copied());
        taken.extend(reverse.keys().copied());
        for (id, found) in forward {
            if let Some((slot, change)) = found
                && reverse[&slot]
            {
                kept.insert(id, slot);
                match change {
                    Change::Shift(by) if !stationary => {
                        moved.insert(id, by);
                    }
                    Change::Resize => {
                        resized.insert(id);
                    }
                    _ => {}
                }
            }
        }
    }
    resized
}

// A planar normal is oriented. A cylinder's axis can be reversed by the exporter.
fn aligned(a: &Face, b: &Face) -> bool {
    a.kind == b.kind
        && match (a.direction, b.direction) {
            (Some(x), Some(y)) => {
                let along = dot(x, y);
                (if a.kind == "plane" {
                    along
                } else {
                    along.abs()
                }) > 1. - 3e-9
            }
            (None, None) => true,
            _ => false,
        }
}

fn alike(a: &Face, b: &Face) -> bool {
    aligned(a, b)
        && (a.area - b.area).abs() <= 1e-4 * a.area.max(1.)
        && match (a.radius, b.radius) {
            (Some(x), Some(y)) => (x - y).abs() <= SAME,
            (None, None) => true,
            _ => false,
        }
}

// A changed planar trim may still lie on the same oriented plane. A changed
// cylindrical wall may retain its axis. These are provisional matches only.
fn same_support(a: &Face, b: &Face) -> bool {
    if !aligned(a, b) {
        return false;
    }
    let Some(dir) = a.direction else {
        return false;
    };
    match a.kind.as_str() {
        "plane" => dot(dir, delta(a.centroid, b.centroid)).abs() <= SAME,
        "cylinder" => a.origin.zip(b.origin).is_some_and(|(x, y)| {
            let d = delta(x, y);
            distance(d, dir.map(|v| v * dot(dir, d))) <= SAME
        }),
        _ => false,
    }
}

struct TrimmedFace<'a> {
    surface: &'a Face,
    trim: Option<Trim<'a>>,
}

fn trimmed_faces<'a>(
    part: &Part,
    faces: BTreeMap<usize, &'a Face>,
    curves: &[Option<Curve<'a>>],
) -> BTreeMap<usize, TrimmedFace<'a>> {
    faces
        .into_iter()
        .map(|(id, surface)| {
            let trim = Trim::read(&part.mesh["face_wires"][id], curves);
            (id, TrimmedFace { surface, trim })
        })
        .collect()
}

// A complete trim is a multiset of neighbouring face IDs, retaining
// multiplicity per wire. Missing edges, splits and merges break the proof.
fn neighbors(
    part: &Part,
    id: usize,
    map: impl Fn(usize) -> Option<usize>,
) -> Option<Vec<Vec<usize>>> {
    let model = part.model.as_ref()?;
    let mut wires = Vec::new();
    for wire in part.mesh["face_wires"][id].as_array()? {
        let mut neighbors = Vec::new();
        for edge in wire.as_array()? {
            let slot = edge[0].as_u64()? as usize;
            let &[a, b] = model.edge_faces().get(slot)?.as_slice() else {
                return None;
            };
            if a == b || (a != id && b != id) {
                return None;
            }
            neighbors.push(map(if a == id { b } else { a })?);
        }
        if neighbors.is_empty() {
            return None;
        }
        neighbors.sort_unstable();
        wires.push(neighbors);
    }
    wires.sort_unstable();
    (!wires.is_empty()).then_some(wires)
}

fn match_faces(
    m: &mut Matches,
    same_source: bool,
    old_curves: &[Option<Curve>],
    new_curves: &[Option<Curve>],
) {
    let (before, after) = (faces(m.old), faces(m.new));
    let named = before.keys().any(|&i| m.old.host_face_id(i).is_some())
        || after.keys().any(|&i| m.new.host_face_id(i).is_some());
    if same_source || named {
        for (&i, face) in &before {
            if let Some(reference) = m.old.face_reference(i)
                && let Some(j) = m.new.face_slot(&reference)
                && m.new.face_reference(j).as_ref() == Some(&reference)
            {
                m.faces.insert(i, j);
                let other = after[&j];
                let by = delta(face.centroid, other.centroid);
                if !alike(face, other) {
                    m.resized_faces.push(i);
                } else if distance(by, [0.; 3]) > SAME {
                    m.moved_faces.insert(i, by);
                }
            }
        }
        return;
    }
    let (before, after) = (
        trimmed_faces(m.old, before, old_curves),
        trimmed_faces(m.new, after, new_curves),
    );
    // A diameter swap can look like two translations or two resizes.
    // Let both hypotheses compete before accepting either of them.
    let resized = pair(
        &before,
        &after,
        |a, b| {
            let (a_trim, b_trim) = a.trim.as_ref().zip(b.trim.as_ref())?;
            // A different wire structure cannot survive the incidence check.
            // Eliminate it before it can compete with a valid candidate.
            if !a_trim.same_wire_structure(b_trim) {
                return None;
            }
            let by = delta(a.surface.centroid, b.surface.centroid);
            // Equal area and radius cannot distinguish differently oriented
            // trims of the same analytic surface, such as pocket fillets.
            if alike(a.surface, b.surface) {
                if a_trim.translates_to(b_trim, by) {
                    Some(Change::Shift(by))
                } else {
                    // A pocket may move in a plane whose outer wire stays put.
                    // The complete remapped neighbourhood must still agree.
                    (a.surface.kind == "plane"
                        && same_support(a.surface, b.surface)
                        && a_trim.same_outer_wire(b_trim))
                    .then_some(Change::Resize)
                }
            } else {
                same_support(a.surface, b.surface).then_some(Change::Resize)
            }
        },
        &mut m.faces,
        &mut m.moved_faces,
    );
    // Prune to a fixed point. A candidate cannot justify another after
    // its own neighborhood failed. Stationary picks need no changed trim.
    loop {
        let failed: Vec<_> = m
            .faces
            .iter()
            .filter_map(|(&i, &j)| {
                if !resized.contains(&i) && !m.moved_faces.contains_key(&i) {
                    return None;
                }
                let old = neighbors(m.old, i, |slot| m.faces.get(&slot).copied());
                let new = neighbors(m.new, j, Some);
                (old.is_none() || old != new).then_some(i)
            })
            .collect();
        if failed.is_empty() {
            break;
        }
        for i in failed {
            m.faces.remove(&i);
            m.moved_faces.remove(&i);
        }
    }
    m.resized_faces
        .extend(resized.into_iter().filter(|id| m.faces.contains_key(id)));
}

struct Edge<'a> {
    curve: Curve<'a>,
    faces: Option<[usize; 2]>,
}

fn edges<'a>(
    part: &Part,
    curves: &[Option<Curve<'a>>],
    map: impl Fn(usize) -> Option<usize>,
) -> BTreeMap<usize, Edge<'a>> {
    let Some(model) = &part.model else {
        return BTreeMap::new();
    };
    curves
        .iter()
        .enumerate()
        .filter_map(|(i, curve)| {
            let curve = (*curve)?;
            let faces = match model.edge_faces()[i].as_slice() {
                &[a, b] if a != b => map(a).zip(map(b)).map(|(a, b)| [a.min(b), a.max(b)]),
                _ => None,
            };
            Some((i, Edge { curve, faces }))
        })
        .collect()
}

fn match_edges(
    m: &mut Matches,
    same_source: bool,
    old_curves: &[Option<Curve>],
    new_curves: &[Option<Curve>],
) {
    let before = edges(m.old, old_curves, |i| m.faces.get(&i).copied());
    if same_source {
        for &i in before.keys() {
            if let Some(reference) = m.old.edge_reference(i)
                && let Some(j) = m.new.edge_slot(&reference)
            {
                m.edges.insert(i, j);
            }
        }
        return;
    }
    let after = edges(m.new, new_curves, Some);
    pair(
        &before,
        &after,
        |a, b| {
            if a.faces.is_some() && a.faces != b.faces {
                return None;
            }
            let (by, _) = translated(a.curve, b.curve)?;
            (a.faces.is_some() || distance(by, [0.; 3]) <= SAME).then_some(Change::Shift(by))
        },
        &mut m.edges,
        &mut m.moved_edges,
    );
    for (&i, &j) in &m.edges {
        if translated(before[&i].curve, after[&j].curve).is_some_and(|(_, reverse)| reverse) {
            m.reversed_edges.insert(i);
        }
    }
    // A resized straight edge must still be the unique intersection of
    // the same two mapped planar faces. A split cannot inherit its ID.
    let planes = faces(m.new);
    let plane_normal = |id: usize| {
        let face = planes.get(&id)?;
        (face.kind == "plane").then_some(face.direction).flatten()
    };
    let candidates = |all: &BTreeMap<usize, Edge>| {
        let mut lines = BTreeMap::new();
        for (&id, e) in all {
            if let Some([a, b]) = e.faces
                && let Some((u, v)) = plane_normal(a).zip(plane_normal(b))
                && dot(u, v).abs() < 1. - 1e-8
            {
                lines
                    .entry([a, b])
                    .and_modify(|v| *v = None)
                    .or_insert(Some(id));
            }
        }
        lines
    };
    let new_lines = candidates(&after);
    let taken: BTreeSet<_> = m.edges.values().copied().collect();
    for (key, i) in candidates(&before) {
        let (Some(i), Some(&Some(j))) = (i, new_lines.get(&key)) else {
            continue;
        };
        if m.edges.contains_key(&i) || taken.contains(&j) {
            continue;
        }
        let Some(([a, b], [c, d])) = before[&i].curve.line().zip(after[&j].curve.line()) else {
            continue;
        };
        let (u, v) = (delta(a, b), delta(c, d));
        let (x, y) = (distance(a, b), distance(c, d));
        if x > SAME && y > SAME && (x - y).abs() > SAME && dot(u, v).abs() > (1. - 1e-8) * x * y {
            m.edges.insert(i, j);
            m.resized_edges.push(i);
            if dot(u, v) < 0. {
                m.reversed_edges.insert(i);
            }
        }
    }
}

/// Match the new part's faces and edges to the old's.
pub fn matches<'a>(old: &'a Part, new: &'a Part) -> Matches<'a> {
    let mut m = Matches {
        old,
        new,
        faces: BTreeMap::new(),
        edges: BTreeMap::new(),
        moved_faces: BTreeMap::new(),
        moved_edges: BTreeMap::new(),
        reversed_edges: BTreeSet::new(),
        resized_faces: Vec::new(),
        resized_edges: Vec::new(),
    };
    let same_source = old.sha256 == new.sha256;
    let (before, after) = (curves(old), curves(new));
    match_faces(&mut m, same_source, &before, &after);
    match_edges(&mut m, same_source, &before, &after);
    m
}

#[test]
fn proximity_cannot_choose_between_translated_copies_or_break_a_stationary_tie() {
    let one = BTreeMap::from([(0, 0.)]);
    for copies in [vec![1., 10.], vec![0., 0., 3.]] {
        let many: BTreeMap<_, _> = copies.into_iter().enumerate().collect();
        for (old, new) in [(&one, &many), (&many, &one)] {
            let mut kept = Slots::new();
            pair(
                old,
                new,
                |a, b| Some(Change::Shift([a - b, 0., 0.])),
                &mut kept,
                &mut BTreeMap::new(),
            );
            assert!(kept.is_empty());
        }
    }
}
