//! Optional traversal for reversible finishing passes on polygonal trims.
mod ball;
mod operation;
mod raster;
#[cfg(test)]
mod start_tests;
pub use ball::BallGuides;
pub use operation::BallFinish;
pub use raster::{zigzag, zigzag_compact};

type XY = [f64; 2];

/// Authorizations for this operation. Both are required.
#[derive(Clone, Copy, Debug, Default)]
pub struct Permissions {
    /// Individual passes and rim arcs may run in either direction.
    pub reverse_passes: bool,
    /// Portions of the supplied rim cuts may be traversed again.
    pub recut_rims: bool,
}

/// Why the caller should retain the original traversal.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refusal {
    DirectionRestricted,
    RecutRestricted,
    InvalidPass,
    InvalidSpacing,
    RasterLimit,
    CurvedRim,
    InvalidRim,
    AmbiguousEndpoint,
    OddEndpointCount,
    CoincidentEndpoints,
    UnmatchedEndpoint,
    BrokenTraversal,
    NoScoredStart,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "boundary traversal declined ({self:?})")
    }
}

impl std::error::Error for Refusal {}

fn dist(a: XY, b: XY) -> f64 {
    chipwise_trig::hypot(a[0] - b[0], a[1] - b[1])
}

fn valid(path: &[XY]) -> bool {
    path.len() >= 2
        && path.windows(2).all(|w| {
            let d = dist(w[0], w[1]);
            d > EPS && (d * d).is_finite()
        })
}

const EPS: f64 = 1e-8;

struct Edge {
    nodes: [usize; 2],
    path: Vec<XY>,
}

fn length(path: &[XY]) -> f64 {
    path.windows(2).map(|w| dist(w[0], w[1])).sum()
}

// Parameter along a segment. Reject nearby but nonincident points.
fn station(p: XY, a: XY, b: XY) -> Option<f64> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l2 = d[0] * d[0] + d[1] * d[1];
    if l2 <= EPS * EPS {
        return None;
    }
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2).clamp(0., 1.);
    (dist(p, [a[0] + t * d[0], a[1] + t * d[1]]) <= EPS).then_some(t)
}

fn locate(p: XY, rim: &[XY]) -> Result<Option<f64>, Refusal> {
    let n = rim.len() - 1;
    let mut hit = None;
    for (j, w) in rim.windows(2).enumerate() {
        let Some(f) = station(p, w[0], w[1]) else {
            continue;
        };
        // Adjacent edges share a vertex, including at the seam.
        let t = if dist(p, w[0]) <= EPS {
            j as f64
        } else if dist(p, w[1]) <= EPS {
            ((j + 1) % n) as f64
        } else {
            j as f64 + f
        };
        if hit.replace(t).is_some_and(|prev| prev != t) {
            return Err(Refusal::AmbiguousEndpoint);
        }
    }

    Ok(hit)
}

/// Attach each already requested rim once, keeping every traversal direction.
/// Supply simple closed rims whose start point and placement among passes
/// are free. Each rim may start at a coincident pass endpoint (within 1e-8
/// mm), or remain a separate cut. Never add travel between distinct ends.
/// The open passes retain their relative order. Use this for a baseline
/// before considering [connect], even when reversals or recuts are denied.
pub fn join_rims(mut paths: Vec<Vec<XY>>, rims: &[Vec<XY>]) -> Result<Vec<Vec<XY>>, Refusal> {
    if paths.iter().any(|p| !valid(p)) {
        return Err(Refusal::InvalidPass);
    }
    let pass_count = paths.len();
    for rim in rims {
        if rim.len() < 4 || !valid(rim) || dist(rim[0], *rim.last().unwrap()) > EPS {
            return Err(Refusal::InvalidRim);
        }
        let n = rim.len() - 1;
        let mut attached = false;
        'ends: for pass in paths[..pass_count].iter_mut().rev() {
            for prepend in [false, true] {
                let q = if prepend {
                    pass[0]
                } else {
                    *pass.last().unwrap()
                };
                let Ok(Some(t)) = locate(q, rim) else {
                    continue;
                };
                // Visit the vertices strictly between t and t+n, then
                // close back at q. Do not duplicate the seam vertex.
                let mut loop_path = vec![q];
                for v in t.floor() as usize + 1..t.ceil() as usize + n {
                    loop_path.push(rim[v % n]);
                }
                loop_path.push(q);
                if !valid(&loop_path) {
                    continue;
                }
                if prepend {
                    loop_path.pop();
                    loop_path.append(pass);
                    *pass = loop_path;
                } else {
                    pass.extend_from_slice(&loop_path[1..]);
                }
                attached = true;
                break 'ends;
            }
        }
        if !attached {
            paths.push(rim.clone());
        }
    }
    Ok(paths)
}

// Every endpoint has one pass and two boundary edges. Double alternating
// boundary arcs to give even degree, except for one pair of open ends.
// This is a feasible walk, not a shortest open postman solver.
/// Return alternative contact polylines, one per connected component.
///
/// Inputs share a planar chart in mm. The caller supplies trimmed open passes
/// and simple closed rims already included as cuts in the same operation.
/// Each pass end must lie on exactly one rim. Joins use pass endpoints within
/// 1e-8 mm of the rim. This is a numerical coincidence threshold only.
///
/// This changes ordering and direction and repeats some rim arcs. It never
/// connects disjoint components. The caller remains responsible for trim
/// validity, projection, cutter clearance, linking and posted verification.
/// Keep the original traversal if the comparison is inconclusive.
pub fn connect(
    paths: &[Vec<XY>],
    rims: &[Vec<XY>],
    permissions: Permissions,
) -> Result<Vec<Vec<XY>>, Refusal> {
    traverse(paths, rims, permissions, None)
}

/// Prefer the highest-scoring feasible open endpoint under the same
/// authorizations as [connect]. Scores must be deterministic. Missing
/// or nonfinite scores exclude a start. The score is only a proposal
/// heuristic, never evidence of entry clearance or machining time.
///
/// Open one rim, leaving two endpoints unpaired. The other rims keep
/// their cheaper alternating pairing. Among these choices, admit only
/// walks within 1e-8 mm of the original recut budget in the input chart.
/// Isolated uncut-by-row rims retain their position before the open trail.
pub fn connect_from(
    paths: &[Vec<XY>],
    rims: &[Vec<XY>],
    permissions: Permissions,
    score: impl Fn(XY) -> Option<f64>,
) -> Result<Vec<Vec<XY>>, Refusal> {
    traverse(paths, rims, permissions, Some(&score))
}

struct Ring {
    first: usize,
    lengths: Vec<f64>,
    paired: f64,
}

// Leaving two rim vertices odd gives the open ends. Between them each
// remaining vertex needs one duplicate incident arc, forcing alternating
// pairs on both chains. The end must be an odd number of arcs away.
// Sweep that end two arcs at a time, swapping one pair per step.
fn choose_start(
    rings: &[Ring],
    edges: &[Edge],
    nodes: &[XY],
    duplicate: &mut Vec<(f64, usize)>,
    score: &dyn Fn(XY) -> Option<f64>,
) -> Result<usize, Refusal> {
    let budget = duplicate.last().ok_or(Refusal::NoScoredStart)?.0;
    let mut best = None;
    let mut rank = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for ring in rings {
        let n = ring.lengths.len();
        for i in 0..n {
            let node = edges[ring.first + i].nodes[0];
            let Some(value) = score(nodes[node]).filter(|v| v.is_finite()) else {
                continue;
            };
            let len = |j: usize| ring.lengths[(i + j) % n];
            let mut cost = (2..n).step_by(2).map(len).sum::<f64>();
            for j in (1..n).step_by(2) {
                let saving = ring.paired - cost;
                if saving + EPS >= budget && (value, saving) > rank {
                    best = Some((ring, i, j, node));
                    rank = (value, saving);
                }
                if j + 2 < n {
                    cost += len(j) - len(j + 1);
                }
            }
        }
    }
    let (ring, i, j, node) = best.ok_or(Refusal::NoScoredStart)?;
    let n = ring.lengths.len();
    duplicate.retain(|&(_, id)| !(ring.first..ring.first + n).contains(&id));
    for k in (1..j).step_by(2).chain((j + 1..n).step_by(2)) {
        let offset = (i + k) % n;
        duplicate.push((ring.lengths[offset], ring.first + offset));
    }
    duplicate.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(node)
}

fn traverse(
    paths: &[Vec<XY>],
    rims: &[Vec<XY>],
    permissions: Permissions,
    score: Option<&dyn Fn(XY) -> Option<f64>>,
) -> Result<Vec<Vec<XY>>, Refusal> {
    use Refusal::*;
    if !permissions.reverse_passes {
        return Err(DirectionRestricted);
    }
    if !permissions.recut_rims {
        return Err(RecutRestricted);
    }
    if paths.is_empty() {
        return Err(InvalidPass);
    }
    let mut nodes = Vec::new();
    let mut edges = vec![];
    for p in paths {
        if !valid(p) {
            return Err(InvalidPass);
        }
        let i = nodes.len();
        nodes.extend([p[0], *p.last().unwrap()]);
        edges.push(Edge {
            nodes: [i, i + 1],
            path: p.clone(),
        });
    }
    let mut seen = vec![false; nodes.len()];
    let mut duplicate = vec![];
    let mut rings = vec![];
    let mut out = vec![];
    for rim in rims {
        if rim.len() < 4 || !valid(rim) || dist(rim[0], *rim.last().unwrap()) > EPS {
            return Err(InvalidRim);
        }
        let n = rim.len() - 1;
        let mut hits = vec![];
        for (i, &p) in nodes.iter().enumerate() {
            let hit = locate(p, rim)?;
            if let Some(t) = hit {
                if seen[i] {
                    return Err(AmbiguousEndpoint);
                }
                seen[i] = true;
                hits.push((t, i));
            }
        }
        if hits.is_empty() {
            out.push(rim.clone());
            continue;
        }
        if hits.len() % 2 != 0 {
            return Err(OddEndpointCount);
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut sets = [vec![], vec![]];
        let mut cost = [0.; 2];
        let first = hits[0];
        hits.push((first.0 + n as f64, first.1));
        for (j, w) in hits.windows(2).enumerate() {
            let [(a, i), (b, k)] = [w[0], w[1]];
            let mut path = vec![nodes[i]];
            for v in a.floor() as usize + 1..b.ceil() as usize {
                path.push(rim[v % n]);
            }
            path.push(nodes[k]);
            if a == b || dist(nodes[i], nodes[k]) <= EPS || !valid(&path) {
                return Err(CoincidentEndpoints);
            }
            let len = length(&path);
            sets[j % 2].push((len, edges.len()));
            cost[j % 2] += len;
            edges.push(Edge {
                nodes: [i, k],
                path,
            });
        }
        let parity = usize::from(cost[1] < cost[0]);
        if score.is_some() {
            let first = edges.len() - (hits.len() - 1);
            rings.push(Ring {
                first,
                lengths: edges[first..].iter().map(|e| length(&e.path)).collect(),
                paired: cost[parity],
            });
        }
        duplicate.append(&mut sets[parity]);
    }
    if seen.contains(&false) {
        return Err(UnmatchedEndpoint);
    }
    duplicate.sort_by(|a, b| a.0.total_cmp(&b.0));
    let open = match score {
        None => duplicate.pop().map(|(_, index)| edges[index].nodes[0]),
        Some(score) => Some(choose_start(&rings, &edges, &nodes, &mut duplicate, score)?),
    };
    for (_, i) in duplicate {
        edges.push(Edge {
            nodes: edges[i].nodes,
            path: edges[i].path.clone(),
        })
    }
    let mut adjacency = vec![vec![]; nodes.len()];
    for (id, edge) in edges.iter().enumerate() {
        for v in edge.nodes {
            adjacency[v].push(id)
        }
    }
    let mut used = vec![false; edges.len()];
    // Hierholzer's algorithm, starting with the only open component.
    for start in open.into_iter().chain(0..nodes.len()) {
        if adjacency[start].is_empty() {
            continue;
        }
        let mut stack = vec![(start, None)];
        let mut tour = vec![];
        while let Some(&(u, incoming)) = stack.last() {
            if let Some(id) = adjacency[u].pop() {
                if used[id] {
                    continue;
                }
                used[id] = true;
                let [a, b] = edges[id].nodes;
                stack.push((if a == u { b } else { a }, Some((id, a != u))));
            } else {
                stack.pop();
                if let Some(e) = incoming {
                    tour.push(e)
                }
            }
        }
        let mut path = vec![nodes[start]];
        for (id, reverse) in tour.into_iter().rev() {
            let p = &mut edges[id].path;
            if reverse {
                p.reverse()
            }
            if dist(*path.last().unwrap(), p[0]) > EPS {
                return Err(BrokenTraversal);
            }
            path.extend_from_slice(&p[1..]);
        }
        if path.len() > 1 {
            out.push(path)
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Refusal::*;
    const ALLOW: Permissions = Permissions {
        reverse_passes: true,
        recut_rims: true,
    };
    fn rect(x: f64) -> Vec<XY> {
        vec![[x, 0.], [x + 4., 0.], [x + 4., 3.], [x, 3.], [x, 0.]]
    }
    #[test]
    fn baseline_never_reverses_a_rim_or_row() {
        let rim = rect(0.);
        let q = [2., 0.];
        let p = [2., 1.];
        let cycle = [q, [4., 0.], [4., 3.], [0., 3.], [0., 0.], q];
        for (row, expected) in [
            (vec![q, p], [cycle.as_slice(), &[p]].concat()),
            (vec![p, q], [&[p][..], cycle.as_slice()].concat()),
        ] {
            assert_eq!(
                join_rims(vec![row], std::slice::from_ref(&rim)).unwrap(),
                vec![expected]
            );
        }
        let corner = vec![[0., 0.], p];
        let joined = join_rims(vec![corner], std::slice::from_ref(&rim)).unwrap();
        assert_eq!(joined[0], [rim.as_slice(), &[p]].concat());
        // The triangle length excess here rounds close to zero, even
        // though the row misses the rim by 100 times the join threshold.
        let miss = vec![[2., 100. * EPS], p];
        assert_eq!(
            join_rims(vec![miss.clone()], std::slice::from_ref(&rim)).unwrap(),
            vec![miss, rim]
        );
    }

    #[test]
    fn two_rows_need_only_one_side_twice() {
        let rows = [
            vec![[0., 1.], [2., 1.2], [4., 1.]],
            vec![[4., 2.], [0., 2.]],
        ];
        let out = connect(&rows, &[rect(0.)], ALLOW).unwrap();
        assert_eq!(out, connect(&rows, &[rect(0.)], ALLOW).unwrap());
        assert_eq!(out.len(), 1);
        assert!((length(&out[0]) - length(&rows[0]) - 19.).abs() < 1e-9);
        for row in rows {
            assert_eq!(
                out[0]
                    .windows(row.len())
                    .filter(|w| **w == row || w.iter().rev().eq(&row))
                    .count(),
                1
            );
        }
    }
    #[test]
    fn shared_vertices_and_disjoint_components() {
        let rows = [vec![[0., 0.], [4., 3.]], vec![[6., 1.], [10., 1.]]];
        let out = connect(&rows, &[rect(0.), rect(6.), rect(12.)], ALLOW).unwrap();
        assert_eq!(out.len(), 3);
        for path in out {
            assert!(
                path.iter()
                    .all(|p| (p[0] / 6.).floor() == (path[0][0] / 6.).floor())
            );
        }
    }
    #[test]
    fn both_authorizations_required() {
        let rows = [vec![[0., 0.], [4., 3.]]];
        assert_eq!(
            connect(
                &rows,
                &[rect(0.)],
                Permissions {
                    reverse_passes: false,
                    ..ALLOW
                }
            ),
            Err(DirectionRestricted)
        );
        assert_eq!(
            connect(
                &rows,
                &[rect(0.)],
                Permissions {
                    recut_rims: false,
                    ..ALLOW
                }
            ),
            Err(RecutRestricted)
        );
    }
    #[test]
    fn invalid_topology_declines() {
        let row = vec![[0., 1.], [4., 1.]];
        assert_eq!(
            connect(&[row.clone(), row.clone()], &[rect(0.)], ALLOW),
            Err(CoincidentEndpoints)
        );
        assert_eq!(
            connect(&[row], &[rect(0.), rect(4.)], ALLOW),
            Err(AmbiguousEndpoint)
        );
        assert_eq!(
            connect(&[vec![[0., 1.], [6., 1.]]], &[rect(0.), rect(6.)], ALLOW),
            Err(OddEndpointCount)
        );
        assert_eq!(
            connect(&[vec![[1., 1.], [2., 1.]]], &[rect(0.)], ALLOW),
            Err(UnmatchedEndpoint)
        );
        let thin = vec![
            [0., 0.],
            [4., 0.],
            [4., 1.5 * EPS],
            [0., 1.5 * EPS],
            [0., 0.],
        ];
        assert_eq!(
            connect(&[vec![[1., 0.75 * EPS], [2., 0.]]], &[thin], ALLOW),
            Err(AmbiguousEndpoint)
        );
    }
    #[test]
    fn malformed_input_declines() {
        for bad in [0., f64::NAN, f64::INFINITY] {
            assert_eq!(
                connect(&[vec![[0., 0.], [bad, 0.]]], &[rect(0.)], ALLOW),
                Err(InvalidPass)
            );
            let mut rim = rect(0.);
            rim[1][0] = bad;
            assert_eq!(
                connect(&[vec![[0., 0.], [4., 3.]]], &[rim], ALLOW),
                Err(InvalidRim)
            );
        }
    }
}
