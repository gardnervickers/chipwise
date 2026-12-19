//! A support can change across an opening even when there is no crease.
//! Restore a straight seam only when the rim records both of its ends,
//! both surfaces contain it, and it divides the local polygon in two.
use super::{AMBIGUOUS, BTreeMap, Face, FaceId, OpeningRim, Point2, lift};
use chipwise_geom::plane2d::triangulate_polygon;

pub(super) struct Zone {
    pub indices: Vec<usize>,
    pub owners: Vec<FaceId>,
}

impl Zone {
    fn divide(&self, i: usize, j: usize, chart: &[Point2]) -> Option<[Self; 2]> {
        let n = self.indices.len();
        let side = |start: usize, stop: usize| {
            let seq = start..=stop;
            let indices: Vec<_> = seq.clone().map(|i| self.indices[i % n]).collect();
            let polygon: Vec<_> = indices.iter().map(|&i| chart[i]).collect();
            let area: f64 = polygon
                .iter()
                .zip(polygon.iter().cycle().skip(1))
                .map(|(&a, &b)| a.perp_dot(b))
                .sum();
            if area <= 0. || triangulate_polygon(&polygon).is_err() {
                return None;
            }
            let mut owners: Vec<_> = seq.map(|i| self.owners[i % n]).collect();
            // The return edge owns the same face as the first edge.
            *owners.last_mut()? = self.owners[start];
            Some(Self { indices, owners })
        };
        Some([side(i, j)?, side(j, n + i)?])
    }
}

pub(super) fn partition(
    rim: &OpeningRim,
    chart: &[Point2],
    supports: &BTreeMap<FaceId, &Face>,
    tolerance: f64,
    stopped: &dyn Fn() -> bool,
) -> Result<Vec<Zone>, String> {
    let n = chart.len();
    let mut zones = vec![Zone {
        indices: (0..n).collect(),
        owners: rim.owners.clone(),
    }];
    if supports.len() == 1 {
        return Ok(zones);
    }
    triangulate_polygon(chart).map_err(|e| e.to_string())?;
    let mut ends = BTreeMap::new();
    for i in 0..n {
        let a = rim.owners[(i + n - 1) % n];
        let b = rim.owners[i];
        if a != b {
            ends.entry((a.min(b), a.max(b)))
                .or_insert_with(Vec::new)
                .push(i);
        }
    }
    for ((a, b), changes) in ends {
        if stopped() {
            return Err(crate::PLAN_CANCELED.into());
        }
        let &[u, v] = changes.as_slice() else {
            continue;
        };
        if rim.owners[u] == rim.owners[v] {
            continue;
        }
        let axis = rim.normal.get();
        let along = |t| rim.vertices[u].lerp(rim.vertices[v], t);
        if ![0.25, 0.5, 0.75].into_iter().all(|t| {
            let p = along(t);
            [a, b]
                .into_iter()
                .all(|id| lift(supports[&id], p, axis).is_some_and(|q| q.distance(p) <= tolerance))
        }) {
            continue;
        }
        let Some((k, i, j)) = zones.iter().enumerate().find_map(|(k, zone)| {
            let i = zone.indices.iter().position(|&x| x == u)?;
            let j = zone.indices.iter().position(|&x| x == v)?;
            Some((k, i.min(j), i.max(j)))
        }) else {
            return Err(AMBIGUOUS.into());
        };
        if let Some([first, second]) = zones[k].divide(i, j, chart) {
            zones[k] = first;
            zones.push(second);
        }
    }
    Ok(zones)
}
