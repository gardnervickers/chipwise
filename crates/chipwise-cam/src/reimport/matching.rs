//! Importer identity is local to one product of one STEP. Across exports,
//! require a one-to-one correspondence, independent of enumeration order.
use super::*;
use std::collections::BTreeSet;

type Point = [f64; 3];
type Slots = BTreeMap<usize, usize>;

fn delta(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| b[i] - a[i])
}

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

fn match_faces(m: &mut Matches, same_source: bool) {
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
    // A diameter swap can look like two translations or two resizes.
    // Let both hypotheses compete before accepting either of them.
    let resized = pair(
        &before,
        &after,
        |a, b| {
            if alike(a, b) {
                Some(Change::Shift(delta(a.centroid, b.centroid)))
            } else {
                same_support(a, b).then_some(Change::Resize)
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
    points: &'a [Point],
    faces: Option<[usize; 2]>,
}

fn edges(part: &Part, map: impl Fn(usize) -> Option<usize>) -> BTreeMap<usize, Edge<'_>> {
    let Some(model) = &part.model else {
        return BTreeMap::new();
    };
    model
        .polylines()
        .enumerate()
        .filter_map(|(i, points)| {
            let points = points.filter(|p| p.len() >= 2)?;
            let faces = match model.edge_faces()[i].as_slice() {
                &[a, b] if a != b => map(a).zip(map(b)).map(|(a, b)| [a.min(b), a.max(b)]),
                _ => None,
            };
            Some((i, Edge { points, faces }))
        })
        .collect()
}

// Compare every sample including the middle of closed curves. Two-point
// lines have no middle sample, so a reversed line must swap both ends.
fn translated(a: &Edge, b: &Edge) -> Option<(Point, bool)> {
    if a.points.len() != b.points.len() {
        return None;
    }
    let along = |reverse: bool| {
        let at = |i: usize| b.points[if reverse { b.points.len() - 1 - i } else { i }];
        let by = delta(a.points[0], at(0));
        a.points
            .iter()
            .enumerate()
            .all(|(i, &p)| distance(delta(p, at(i)), by) <= SAME)
            .then_some(by)
    };
    match (along(false), along(true)) {
        (Some(by), None) => Some((by, false)),
        (None, Some(by)) => Some((by, true)),
        _ => None,
    }
}

fn match_edges(m: &mut Matches, same_source: bool) {
    let before = edges(m.old, |i| m.faces.get(&i).copied());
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
    let after = edges(m.new, Some);
    pair(
        &before,
        &after,
        |a, b| {
            if a.faces.is_some() && a.faces != b.faces {
                return None;
            }
            let (by, _) = translated(a, b)?;
            (a.faces.is_some() || distance(by, [0.; 3]) <= SAME).then_some(Change::Shift(by))
        },
        &mut m.edges,
        &mut m.moved_edges,
    );
    for (&i, &j) in &m.edges {
        if translated(&before[&i], &after[&j]).is_some_and(|(_, reverse)| reverse) {
            m.reversed_edges.insert(i);
        }
    }
    // A resized straight edge must still be the unique intersection of
    // the same two mapped planar faces. A split cannot inherit its ID.
    let planes = faces(m.new);
    let candidates = |all: &BTreeMap<usize, Edge>| {
        let mut lines = BTreeMap::new();
        for (&id, e) in all {
            if let Some(pair) = e.faces
                && pair
                    .iter()
                    .all(|i| planes.get(i).is_some_and(|f| f.kind == "plane"))
            {
                lines
                    .entry(pair)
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
        let ([a, b], [c, d]) = (before[&i].points, after[&j].points) else {
            continue;
        };
        let (u, v) = (delta(*a, *b), delta(*c, *d));
        let (x, y) = (distance(*a, *b), distance(*c, *d));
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
    match_faces(&mut m, same_source);
    match_edges(&mut m, same_source);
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
