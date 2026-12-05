//! Index the edges crossing each horizontal interval for repeated stock queries.
use clipper2_rust::{Path64, Point64, PointInPolygonResult, cross_product_sign};

pub(super) struct RingIndex {
    low: i64,
    interval: i64,
    edges: Vec<Vec<[Point64; 2]>>,
}

impl RingIndex {
    pub(super) fn new(ring: &Path64, low: i64, high: i64) -> Self {
        let interval = ((high - low) / 64).max(1);
        let row = |y| ((y - low) / interval) as usize;
        let mut edges = vec![Vec::new(); row(high) + 1];
        for (&p, &q) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let [a, b] = if p.y <= q.y { [p, q] } else { [q, p] };
            for bin in &mut edges[row(a.y)..=row(b.y)] {
                bin.push([a, b]);
            }
        }
        Self {
            low,
            interval,
            edges,
        }
    }

    /// A lower vertex is included in the crossing parity and an upper one
    /// is excluded. Both still participate in the exact boundary test.
    pub(super) fn locate(&self, p: Point64) -> PointInPolygonResult {
        let mut inside = false;
        for &[a, b] in &self.edges[((p.y - self.low) / self.interval) as usize] {
            if p.y < a.y || p.y > b.y || p.x < a.x.min(b.x) {
                continue;
            }
            if p.x > a.x.max(b.x) {
                inside ^= p.y < b.y;
                continue;
            }
            let side = cross_product_sign(a, b, p);
            if side == 0 {
                return PointInPolygonResult::IsOn;
            }
            inside ^= p.y < b.y && side < 0;
        }
        if inside {
            PointInPolygonResult::IsInside
        } else {
            PointInPolygonResult::IsOutside
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipper2_rust::point_in_polygon;

    #[test]
    fn interval_queries_match_clipper_at_edges_and_vertices() {
        let ring = [
            (0, 0),
            (30, 8),
            (18, 14),
            (30, 20),
            (12, 20),
            (7, 28),
            (0, 28),
        ]
        .map(|(x, y)| Point64::new(x, y))
        .to_vec();
        for path in [ring.clone(), ring.into_iter().rev().collect()] {
            let index = RingIndex::new(&path, 0, 28);
            for y in 0..=28 {
                for x in -1..=31 {
                    let p = Point64::new(x, y);
                    assert_eq!(index.locate(p), point_in_polygon(p, &path), "{p:?}");
                }
            }
        }
    }
}
