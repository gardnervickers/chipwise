use std::collections::{HashMap, HashSet};

use chipwise_geom::{Aabb2, Point2, Vec2};

/// The XY footprint of previously cut lines at a single flat-tool depth.
/// A non-cutting shortcut can reuse this footprint at the same axis and
/// depth. The caller still checks non-cutting tool surfaces and fixed obstacles.
///
/// This is a certificate, not a stock model (#137): it is derived from the
/// cuts of the one piece being linked, whose stock snapshot predates them,
/// and is dropped with the piece. The link tests replay a move it certifies
/// into real stock and require the stock to agree.
pub struct ClearedPlane {
    radius: f64,
    execution_margin: f64,
    chords: Vec<Chord>,
    bins: HashMap<[i64; 2], Vec<usize>>,
    stations: HashSet<[u64; 2]>,
    stock: Option<Aabb2>,
}

struct Chord {
    from: Point2,
    delta: Vec2,
    inverse_length_squared: f64,
}

impl ClearedPlane {
    /// Begin an empty footprint for a flat tool with the supplied radius.
    pub fn new(radius: f64) -> Self {
        Self {
            radius,
            execution_margin: 0.0,
            chords: Vec::new(),
            bins: HashMap::new(),
            stations: HashSet::new(),
            stock: None,
        }
    }

    /// Also certify space outside this enclosing projection of incoming stock.
    /// Fixed objects and all non-cutting tool surfaces still require checks.
    pub fn with_stock_bound(mut self, stock: Option<Aabb2>) -> Self {
        self.stock = stock;
        self
    }

    /// Require room for execution error when replacing the original cut
    /// chord. End disks still reuse exactly the same posted stations.
    pub fn with_execution_margin(mut self, margin: f64) -> Self {
        self.execution_margin = margin;
        self
    }

    /// Commit one already executed cutting line at this depth.
    pub fn cut(&mut self, from: Point2, to: Point2) {
        let delta = to - from;
        let length_squared = delta.length_squared();
        if !(length_squared > 0.0 && length_squared.is_finite()) {
            return;
        }
        self.stations.insert(station_key(from));
        self.stations.insert(station_key(to));
        let Some(first) = self.bin(from.min(to) - Vec2::splat(self.radius)) else {
            return;
        };
        let Some(last) = self.bin(from.max(to) + Vec2::splat(self.radius)) else {
            return;
        };
        if last.iter().zip(first).any(|(a, b)| a - b > 16) {
            return;
        }
        let index = self.chords.len();
        self.chords.push(Chord {
            from,
            delta,
            inverse_length_squared: length_squared.recip(),
        });
        for y in first[1]..=last[1] {
            for x in first[0]..=last[0] {
                self.bins.entry([x, y]).or_default().push(index);
            }
        }
    }

    /// True only if earlier cuts cover the entire planar sweep of this line.
    pub fn contains(&self, from: Point2, to: Point2) -> bool {
        let length = from.distance(to);
        if !(length > 0.0 && length <= 16.0 * self.radius)
            || ![from, to]
                .into_iter()
                .all(|point| self.stations.contains(&station_key(point)))
        {
            return false;
        }
        // The end disks coincide with prior stations. The rest of the sweep
        // is the rectangular strip between them. Convexity lets any single
        // capsule that contains a rectangle's corners certify its interior.
        let width = ((to - from) / length).perp() * self.radius;
        let corner = from - width;
        let mut remaining = 96;
        self.cover_rectangle(corner, to - from, 2.0 * width, &mut remaining)
    }

    fn bin(&self, point: Point2) -> Option<[i64; 2]> {
        let cell = (point / self.radius).floor();
        (cell.is_finite() && cell.abs().max_element() < (1_i64 << 48) as f64)
            .then(|| [cell.x as i64, cell.y as i64])
    }

    fn cover_rectangle(&self, from: Point2, u: Vec2, v: Vec2, remaining: &mut usize) -> bool {
        if *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        let centre = from + (u + v) * 0.5;
        let vertices = [from, from + u, from + v, from + u + v];
        let scale = from.abs().max(centre.abs()).max_element() + self.radius;
        let guard = 128.0 * f64::EPSILON * scale + self.execution_margin;
        let outside = self.stock.is_some_and(|stock| {
            let bounds = Aabb2::from_points(vertices).expanded(guard);
            !bounds.intersects(&stock)
        });
        if outside {
            return true;
        }
        let Some(indices) = self.bin(centre).and_then(|bin| self.bins.get(&bin)) else {
            return false;
        };
        let radius = self.radius - guard;
        if radius <= 0.0 {
            return false;
        }
        let radius_squared = radius * radius;
        let mut centre_covered = false;
        for &index in indices.iter().rev().take(64) {
            let chord = &self.chords[index];
            let contains = |point| {
                let offset: Vec2 = point - chord.from;
                let t = (offset.dot(chord.delta) * chord.inverse_length_squared).clamp(0.0, 1.0);
                (offset - t * chord.delta).length_squared() <= radius_squared
            };
            if contains(centre) {
                centre_covered = true;
                if vertices.into_iter().all(contains) {
                    return true;
                }
            }
        }
        if (!centre_covered && self.stock.is_none_or(|stock| stock.contains_point(centre)))
            || u.length_squared().max(v.length_squared()) <= self.radius.powi(2) / 256.0
        {
            return false;
        }
        let (u, v) = if v.length_squared() > u.length_squared() {
            (v, u)
        } else {
            (u, v)
        };
        let half = u * 0.5;
        self.cover_rectangle(from, half, v, remaining)
            && self.cover_rectangle(from + half, half, v, remaining)
    }
}

fn station_key(point: Point2) -> [u64; 2] {
    point
        .to_array()
        .map(|x| if x == 0.0 { 0 } else { x.to_bits() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_needs_clearance_between_the_cut_stations() {
        let mut stock = ClearedPlane::new(2.0);
        let a = Point2::new(0.0, 0.0);
        let b = Point2::new(6.0, 0.0);
        stock.cut(Point2::new(-1.0, 0.0), a);
        stock.cut(b, Point2::new(7.0, 0.0));
        assert!(!stock.contains(a, b));
        for y in [-1.0, 1.0] {
            stock.cut(Point2::new(-1.0, y), Point2::new(7.0, y));
        }
        assert!(stock.contains(a, b));
        assert!(stock.contains(b, a));
        assert!(!stock.contains(a, Point2::new(5.9, 0.0)));
    }

    #[test]
    fn the_stock_bound_only_certifies_the_exterior() {
        let bounds = Aabb2 {
            min: Point2::new(-2.0, 0.0),
            max: Point2::new(8.0, 10.0),
        };
        let mut cleared = ClearedPlane::new(2.0).with_stock_bound(Some(bounds));
        for y in [-3.0, -1.0, 3.0] {
            let from = Point2::new(0.0, y);
            let to = Point2::new(6.0, y);
            cleared.cut(Point2::new(-1.0, y), from);
            cleared.cut(to, Point2::new(7.0, y));
            assert_eq!(cleared.contains(from, to), y == -3.0);
        }
    }

    #[test]
    fn a_shortcut_needs_room_for_posted_rounding() {
        let a = Point2::ZERO;
        let b = Point2::new(6.0, 0.0);
        let footprint = |margin| {
            let mut cleared = ClearedPlane::new(2.0).with_execution_margin(margin);
            cleared.cut(a - Point2::X, a);
            cleared.cut(b, b + Point2::X);
            for y in [-1.0, 1.0] {
                let offset = Point2::new(0.0, y);
                cleared.cut(a - Point2::X + offset, b + Point2::X + offset);
            }
            cleared
        };
        assert!(footprint(0.01).contains(a, b));
        assert!(!footprint(1.10).contains(a, b));
    }
}
