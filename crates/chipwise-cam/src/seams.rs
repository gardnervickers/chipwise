//! Join the STEP mesh's faces at their shared edges.
//!
//! The tessellator meshes one face at a time, so two faces that share a
//! B-rep edge each put their own vertices on it. Their triangles then meet
//! with gaps and T-junctions: a front that walks the surface, such as a
//! scallop level, stops at every seam, and a mesh welded by position stays
//! open there. [`stitch`] gives both sides of each seam the same vertices.

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

type P = [f64; 3];

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn distance(a: P, b: P) -> f64 {
    dot(sub(a, b), sub(a, b)).sqrt()
}

/// Gives the faces of a STEP mesh (`positions`, `indices` and per-face
/// triangle ranges in `faces`) common vertices where they meet. Only faces
/// that `adjacent` names as B-rep neighbours are joined, and only within
/// `tolerance_mm`, the tessellation's chord deviation: both sides of an edge
/// lie on the same curve, each chord within that of it.
///
/// A border vertex of one face within the tolerance of a neighbour's border
/// vertex moves onto it. One that lies on a neighbour's border edge splits
/// that edge's triangle there, with a copy of the vertex. Afterwards both
/// sides of a seam have vertices at the same positions, so a weld of exact
/// duplicates closes it. Faces keep their triangles together and in order.
pub(crate) fn stitch(
    mesh: &mut Value,
    adjacent: impl Fn(usize) -> Vec<usize>,
    tolerance_mm: f64,
) -> Result<(), String> {
    let read = |key: &str| -> Result<Vec<f64>, String> {
        serde_json::from_value(mesh[key].clone()).map_err(|error| format!("mesh {key}: {error}"))
    };
    let flat = read("positions")?;
    let mut positions: Vec<P> = flat.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
    let indices: Vec<usize> = serde_json::from_value(mesh["indices"].clone())
        .map_err(|error| format!("mesh indices: {error}"))?;
    let ranges: Vec<[usize; 2]> = serde_json::from_value(mesh["faces"].clone())
        .map_err(|error| format!("mesh faces: {error}"))?;
    let mut triangles: Vec<[usize; 3]> = indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let mut face_of = vec![usize::MAX; triangles.len()];
    for (face, &[start, count]) in ranges.iter().enumerate() {
        face_of
            .get_mut(start..start + count)
            .ok_or("mesh face range is out of bounds")?
            .fill(face);
    }
    if face_of.contains(&usize::MAX) || triangles.iter().flatten().any(|&i| i >= positions.len()) {
        return Err("mesh triangles are missing faces or vertices".into());
    }

    // Sides used by one triangle of their face, as (triangle, side).
    let mut uses: HashMap<[usize; 2], Vec<(usize, usize)>> = HashMap::new();
    for (t, triangle) in triangles.iter().enumerate() {
        for side in 0..3 {
            let (a, b) = (triangle[side], triangle[(side + 1) % 3]);
            uses.entry([a.min(b), a.max(b)]).or_default().push((t, side));
        }
    }
    let mut sides: Vec<_> = uses
        .into_values()
        .filter_map(|uses| match uses.as_slice() {
            [only] => Some(*only),
            _ => None,
        })
        .collect();
    sides.sort_unstable();
    let mut border: Vec<Option<usize>> = vec![None; positions.len()];
    for &(t, side) in &sides {
        for k in [side, (side + 1) % 3] {
            border[triangles[t][k]] = Some(face_of[t]);
        }
    }
    let neighbours: Vec<HashSet<usize>> = (0..ranges.len())
        .map(|face| adjacent(face).into_iter().collect())
        .collect();
    let joins = |a: usize, b: usize| neighbours[a].contains(&b);
    // Within one face, only vertices of different triangles fans join: the
    // two sides of a closed surface's seam.
    let mut fans: Vec<Vec<usize>> = vec![Vec::new(); positions.len()];
    for (t, triangle) in triangles.iter().enumerate() {
        for &v in triangle {
            fans[v].push(t);
        }
    }
    let apart = |u: usize, v: usize| {
        !fans[u]
            .iter()
            .any(|&t| triangles[t].contains(&v))
    };

    let cell = (4.0 * tolerance_mm).max(0.5);
    let key = |p: P| p.map(|x| (x / cell).floor() as i64);
    let around = |[x, y, z]: [i64; 3]| {
        (x - 1..=x + 1).flat_map(move |x| {
            (y - 1..=y + 1).flat_map(move |y| (z - 1..=z + 1).map(move |z| [x, y, z]))
        })
    };

    // Move border vertices onto a neighbour's vertex at the same point.
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    for v in 0..positions.len() {
        let Some(face) = border[v] else { continue };
        let point = positions[v];
        let onto = around(key(point))
            .filter_map(|cell| grid.get(&cell))
            .flatten()
            .copied()
            .filter(|&u| {
                border[u].is_some_and(|other| joins(face, other) && (other != face || apart(u, v)))
                    && distance(positions[u], point) <= tolerance_mm
            })
            .min_by(|&a, &b| {
                distance(positions[a], point).total_cmp(&distance(positions[b], point))
            });
        match onto {
            Some(u) => positions[v] = positions[u],
            None => grid.entry(key(point)).or_default().push(v),
        }
    }

    // Split each border side at the neighbours' border vertices on it.
    let mut splits: HashMap<usize, (usize, Vec<P>)> = HashMap::new();
    for &(t, side) in &sides {
        let face = face_of[t];
        let (pa, pb) = (positions[triangles[t][side]], positions[triangles[t][(side + 1) % 3]]);
        let length = distance(pa, pb);
        if length <= 2.0 * tolerance_mm {
            continue;
        }
        let direction = sub(pb, pa).map(|x| x / length);
        let [lo, hi] = [0, 1].map(|end| {
            key(std::array::from_fn(|axis| {
                if end == 0 { pa[axis].min(pb[axis]) } else { pa[axis].max(pb[axis]) }
            }))
        });
        let mut found: Vec<(f64, P)> = Vec::new();
        for x in lo[0] - 1..=hi[0] + 1 {
            for y in lo[1] - 1..=hi[1] + 1 {
                for z in lo[2] - 1..=hi[2] + 1 {
                    for &v in grid.get(&[x, y, z]).into_iter().flatten() {
                        let (a, b) = (triangles[t][side], triangles[t][(side + 1) % 3]);
                        if v == a
                            || v == b
                            || !border[v].is_some_and(|other| {
                                joins(face, other) && (other != face || apart(v, a) && apart(v, b))
                            })
                        {
                            continue;
                        }
                        let p = positions[v];
                        let along = dot(sub(p, pa), direction);
                        let foot = std::array::from_fn(|axis| pa[axis] + direction[axis] * along);
                        if along > tolerance_mm
                            && along < length - tolerance_mm
                            && distance(foot, p) <= tolerance_mm
                            && !found.iter().any(|(_, q)| *q == p)
                        {
                            found.push((along, p));
                        }
                    }
                }
            }
        }
        if found.is_empty() {
            continue;
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        // A triangle with two split sides is a sliver at a corner; the
        // first side is enough to join the seam there.
        splits
            .entry(t)
            .or_insert((side, found.into_iter().map(|(_, p)| p).collect()));
    }

    let mut stitched = Vec::with_capacity(triangles.len() + 2 * splits.len());
    let mut counts = vec![0; ranges.len()];
    for (t, triangle) in triangles.iter_mut().enumerate() {
        let face = face_of[t];
        match splits.remove(&t) {
            Some((side, points)) => {
                let (a, b, c) = (
                    triangle[side],
                    triangle[(side + 1) % 3],
                    triangle[(side + 2) % 3],
                );
                let mut chain = vec![a];
                for point in points {
                    chain.push(positions.len());
                    positions.push(point);
                }
                chain.push(b);
                for pair in chain.windows(2) {
                    stitched.push([pair[0], pair[1], c]);
                    counts[face] += 1;
                }
            }
            None => {
                stitched.push(*triangle);
                counts[face] += 1;
            }
        }
    }
    // Faces' triangles stay contiguous because the input ranges were in
    // triangle order; keep the ranges in that same order.
    let mut order: Vec<usize> = (0..ranges.len()).collect();
    order.sort_by_key(|&face| ranges[face][0]);
    let mut start = 0;
    let mut faces = vec![[0, 0]; ranges.len()];
    for face in order {
        faces[face] = [start, counts[face]];
        start += counts[face];
    }
    mesh["positions"] = json!(positions.concat());
    mesh["indices"] = json!(stitched.concat());
    mesh["faces"] = json!(faces);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two faces meshed apart. The left meets the seam x = 1 in one edge,
    /// the right in two, its middle vertex a little off the left's chord,
    /// and its corners a hair from the left's.
    fn pair() -> Value {
        json!({
            "positions": [
                0.0, 0.0, 0.0,  1.0, 0.0, 0.0,  1.0, 2.0, 0.0,  0.0, 2.0, 0.0,
                1.0005, 0.0, 0.0,  1.002, 1.0, 0.0,  1.0, 2.0005, 0.0,  2.0, 0.0, 0.0,  2.0, 2.0, 0.0
            ],
            "indices": [0, 1, 2,  0, 2, 3,  4, 7, 5,  5, 7, 8,  5, 8, 6],
            "faces": [[0, 2], [2, 3]],
        })
    }

    fn open_sides(mesh: &Value) -> usize {
        let positions: Vec<f64> = serde_json::from_value(mesh["positions"].clone()).unwrap();
        let indices: Vec<usize> = serde_json::from_value(mesh["indices"].clone()).unwrap();
        // Weld exact duplicates, as the planner's mesh does.
        let id = |i: usize| positions[3 * i..3 * i + 3].iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let mut count: HashMap<Vec<Vec<u64>>, usize> = HashMap::new();
        for t in indices.chunks_exact(3) {
            for side in 0..3 {
                let mut edge = vec![id(t[side]), id(t[(side + 1) % 3])];
                edge.sort();
                *count.entry(edge).or_default() += 1;
            }
        }
        count.values().filter(|&&n| n == 1).count()
    }

    #[test]
    fn neighbouring_faces_share_their_seam_vertices() {
        let mut mesh = pair();
        assert_eq!(open_sides(&mesh), 9);
        stitch(&mut mesh, |face| vec![1 - face], 0.005).unwrap();
        // Only the outline is left open.
        assert_eq!(open_sides(&mesh), 6);
        assert_eq!(mesh["faces"], json!([[0, 3], [3, 3]]));
    }

    #[test]
    fn faces_that_are_not_neighbours_or_are_apart_stay_open() {
        let mut mesh = pair();
        stitch(&mut mesh, |_| vec![], 0.005).unwrap();
        assert_eq!(open_sides(&mesh), 9);
        let mut mesh = pair();
        stitch(&mut mesh, |face| vec![1 - face], 0.0001).unwrap();
        assert_eq!(open_sides(&mesh), 9);
    }
}
