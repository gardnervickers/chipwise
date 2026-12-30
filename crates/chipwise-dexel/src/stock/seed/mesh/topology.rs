//! An embedded closed 2-manifold in R³ separates space. Require every
//! edge twice, a single cycle at each vertex and only simplicial contacts.
//! Comparing positions by value accommodates triangle soups and signed zero.
use super::{
    Budget, Face, LARGEST, PartMesh, Point, Reason, SMALLEST, Stop, edges, envelope, plane,
    same_sign, side,
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

type Key = [u64; 3];

fn key(p: Point) -> Key {
    p.map(|x| if x == 0. { 0 } else { x.to_bits() })
}

fn projection([a, b, c]: Face) -> Option<usize> {
    (0..3).find(|&i| side(i, a, b, c) != 0.)
}

fn on_face(face: Face, drop: usize, p: Point) -> bool {
    let [a, b, c] = face;
    let winding = side(drop, a, b, c);
    edges(face).into_iter().all(|(a, b)| {
        let s = side(drop, a, b, p);
        s == 0. || same_sign(s, winding)
    })
}

/// The segment may meet the triangle only at a shared vertex or edge.
fn compatible(a: Point, b: Point, face: Face, drop: usize) -> bool {
    let pa = plane(face, a);
    let pb = plane(face, b);
    if same_sign(pa, pb) {
        return true;
    }
    if pa != 0. && pb != 0. {
        // Opposite sides of the plane. The signed tetrahedra around
        // the segment agree weakly iff its intersection is in the face.
        let s = edges(face).map(|(p, q)| plane([a, b, p], q));
        return s.iter().any(|&v| v > 0.) && s.iter().any(|&v| v < 0.);
    }
    if (pa == 0. && !face.contains(&a) && on_face(face, drop, a))
        || (pb == 0. && !face.contains(&b) && on_face(face, drop, b))
    {
        return false;
    }
    if pa != 0. || pb != 0. {
        return true;
    }
    // Coplanar. Non-shared endpoint touches (including a partial overlap
    // along a collinear edge) are caught in the two directed passes.
    // It remains to reject proper crossings in this projection.
    edges(face).into_iter().all(|(p, q)| {
        !same_sign(side(drop, a, b, p), -side(drop, a, b, q))
            || !same_sign(side(drop, p, q, a), -side(drop, p, q, b))
    })
}

fn simplicial(a: Face, b: Face) -> bool {
    if a.iter().all(|p| b.contains(p)) {
        return false;
    }
    let Some((i, j)) = projection(a).zip(projection(b)) else {
        return false;
    };
    edges(a).into_iter().all(|(p, q)| compatible(p, q, b, j))
        && edges(b).into_iter().all(|(p, q)| compatible(p, q, a, i))
}

pub(super) fn validate(
    surface: &PartMesh,
    budget: &mut Budget<'_>,
) -> Result<Option<[u8; 32]>, Stop> {
    let Some(faces) = surface.original_faces() else {
        return Ok(None);
    };
    let n = faces.len();
    if n < 4 || n > u32::MAX as usize / 3 {
        return Ok(None);
    }
    // Two maps with at most 3n entries each (32 and 16 byte entries,
    // plus control bytes, < 2.3 buckets per requested slot for n>=4).
    // Also three dense arrays for vertices, faces and adjacency. No
    // contact pairs are retained. Traversal uses the existing mesh BVH.
    let bytes = n
        .checked_mul(448)
        .and_then(|b| b.checked_add(1024))
        .ok_or(Stop::Unknown(Reason::Memory))?;
    budget.reserve(bytes)?;
    let result = validate_faces(surface, faces, budget);
    budget.release(bytes);
    result
}

fn validate_faces(
    surface: &PartMesh,
    faces: impl ExactSizeIterator<Item = Face>,
    budget: &mut Budget<'_>,
) -> Result<Option<[u8; 32]>, Stop> {
    let n = faces.len();
    let mut vertices = HashMap::<Key, u32>::with_capacity(n * 3);
    let mut twins = HashMap::<[u32; 2], (u32, u32)>::with_capacity(n * 3);
    let mut stars = Vec::<(u32, u32)>::with_capacity(n * 3);
    let mut ids = Vec::with_capacity(n);
    let mut adjacent = vec![[u32::MAX; 3]; n];
    let mut hash = Sha256::new();
    hash.update(b"triangle parity/v1");
    for (i, face) in faces.enumerate() {
        budget.charge(1)?;
        if face
            .iter()
            .flatten()
            .any(|x| *x != 0. && !(SMALLEST..=LARGEST).contains(&x.abs()))
            || projection(face).is_none()
        {
            return Ok(None);
        }
        for x in face.into_iter().flatten() {
            hash.update(x.to_le_bytes());
        }
        let v = face.map(|p| {
            let id = *vertices.entry(key(p)).or_insert_with(|| {
                stars.push((i as u32, 0));
                (stars.len() - 1) as u32
            });
            stars[id as usize].1 += 1;
            id
        });
        ids.push(v);
        for j in 0..3 {
            let (a, b) = (v[j], v[(j + 1) % 3]);
            let entry = twins
                .entry([a.min(b), a.max(b)])
                .or_insert((i as u32, j as u32));
            if entry.0 != i as u32 {
                let peer = &mut adjacent[entry.0 as usize][entry.1 as usize];
                if *peer != u32::MAX {
                    return Ok(None);
                }
                *peer = i as u32;
                adjacent[i][j] = entry.0;
            }
        }
        let bounds = envelope(face);
        let valid = surface.visit_box::<Stop>(bounds.min, bounds.max, |candidate| {
            budget.charge(1)?;
            Ok(candidate.is_none_or(|(other, t)| other >= i || simplicial(face, t)))
        })?;
        if !valid {
            return Ok(None);
        }
    }
    // Every incident face has two neighbours at this vertex. Follow one
    // cycle and require that it visits the entire star (no pinched fans).
    for (v, (start, count)) in stars.into_iter().enumerate() {
        let mut last = u32::MAX;
        let mut current = start;
        for visited in 0..count {
            budget.charge(1)?;
            if current == u32::MAX || (current == start && visited != 0) {
                return Ok(None);
            }
            let i = current as usize;
            let Some(j) = ids[i].iter().position(|&id| id == v as u32) else {
                return Ok(None);
            };
            let next = adjacent[i][j];
            let other = adjacent[i][(j + 2) % 3];
            if next == u32::MAX || other == u32::MAX || next == other {
                return Ok(None);
            }
            (last, current) = (current, if next != last { next } else { other });
        }
        if current != start {
            return Ok(None);
        }
    }
    Ok(Some(hash.finalize().into()))
}
