//! Weighted signed-distance blend of the cleared front and the inset wall.
use super::super::*;
use super::field;

const MAX_STATIONS: f64 = 65_536.0;

pub(super) fn rings(
    domain: &Paths64,
    cleared: &Paths64,
    radius: f64,
    step: f64,
    advance: f64,
) -> Paths64 {
    let front = offset(cleared, advance - radius, EndType::Polygon);
    let Some((low, high)) = bounds(&front) else {
        return Vec::new();
    };
    let wall = Boundary::new(domain);
    let front_boundary = Boundary::new(&front);
    let inset = wall_inset(&front_boundary.edges, &wall);
    let t = ((6.0 * step - inset) / (3.0 * step)).clamp(0.0, 1.0);
    let weight = t * t * (3.0 - 2.0 * t);
    if weight == 0.0 {
        return intersect_64(&front, domain, FillRule::NonZero);
    }

    // Keep the candidate within a bounded displacement of the ordinary
    // offset. In particular, shrinking advance must also shrink the maximum
    // outward excursion of the morph, even when the walls are asymmetric.
    let excursion = 0.5 * advance;
    let extent = [high[0] - low[0], high[1] - low[1]];
    let pitch = (SAMPLE / 2.0)
        .min(step / 6.0)
        .max(4.0 * SAG)
        .max((extent[0] * extent[1] / (0.8 * MAX_STATIONS)).sqrt())
        .max(extent[0].max(extent[1]) / (MAX_STATIONS / 8.0));
    let padding = excursion + 2.0 * pitch;
    let origin = low.map(|v| v - padding);
    let [width, height] = extent.map(|v| ((v + 2.0 * padding) / pitch).ceil() as usize + 1);
    if width.saturating_mul(height) as f64 > MAX_STATIONS {
        return intersect_64(&front, domain, FillRule::NonZero);
    }

    let values: Vec<_> = (0..width * height)
        .map(|i| {
            let point = [
                origin[0] + (i % width) as f64 * pitch,
                origin[1] + (i / width) as f64 * pitch,
            ];
            let circular = front_boundary.signed_distance(point, padding);
            if circular.abs() > excursion + 1.5 * pitch {
                return circular;
            }
            // The wall distance plus the inset has the inward offset as its
            // zero set, even when the inset has more than one component.
            let pocket = wall.signed_distance(point, inset + padding + excursion / weight) + inset;
            let blend = circular + weight * (pocket - circular);
            blend.clamp(circular - excursion, circular + excursion)
        })
        .collect();
    let guides = field::rings_from_values(width, height, &values, 0.0, origin, pitch);
    intersect_64(&guides, domain, FillRule::NonZero)
}

/// The median by perimeter gives the wall offset the same representative
/// clearance as the circular front without relying on a common radial centre.
fn wall_inset(edges: &[Edge], wall: &Boundary) -> f64 {
    let mut distances: Vec<_> = edges
        .iter()
        .map(|edge| {
            let point = mix(edge.a, edge.b, 0.5);
            (
                -wall.signed_distance(point, f64::INFINITY),
                distance(edge.a, edge.b),
            )
        })
        .collect();
    distances.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let half = 0.5 * distances.iter().map(|&(_, len)| len).sum::<f64>();
    let mut travelled = 0.0;
    for (distance, len) in distances {
        travelled += len;
        if travelled >= half {
            return distance.max(0.0);
        }
    }
    0.0
}

fn bounds(paths: &Paths64) -> Option<(Point, Point)> {
    let mut points = paths.iter().flatten().copied().map(mm);
    let first = points.next()?;
    Some(points.fold((first, first), |(low, high), p| {
        (
            [low[0].min(p[0]), low[1].min(p[1])],
            [high[0].max(p[0]), high[1].max(p[1])],
        )
    }))
}

struct Boundary {
    region: Region,
    edges: Vec<Edge>,
}

struct Edge {
    a: Point,
    b: Point,
    delta: Point,
    inv_len_squared: f64,
    low: Point,
    high: Point,
}

impl Boundary {
    fn new(paths: &Paths64) -> Self {
        let edges = paths
            .iter()
            .flat_map(|ring| ring.iter().zip(ring.iter().cycle().skip(1)))
            .filter(|(a, b)| a != b)
            .map(|(&a, &b)| {
                let (a, b) = (mm(a), mm(b));
                let delta = sub(b, a);
                Edge {
                    a,
                    b,
                    delta,
                    inv_len_squared: dot(delta, delta).recip(),
                    low: [a[0].min(b[0]), a[1].min(b[1])],
                    high: [a[0].max(b[0]), a[1].max(b[1])],
                }
            })
            .collect();
        Self {
            region: Region::indexed(paths),
            edges,
        }
    }

    fn signed_distance(&self, point: Point, cap: f64) -> f64 {
        let mut closest = cap * cap;
        for edge in &self.edges {
            let dx = point[0] - point[0].clamp(edge.low[0], edge.high[0]);
            let dy = point[1] - point[1].clamp(edge.low[1], edge.high[1]);
            if dx * dx + dy * dy < closest {
                let t =
                    (dot(sub(point, edge.a), edge.delta) * edge.inv_len_squared).clamp(0.0, 1.0);
                let normal = sub(point, mix(edge.a, edge.b, t));
                closest = closest.min(dot(normal, normal));
            }
        }
        let distance = closest.sqrt();
        if self.region.contains(point) {
            -distance
        } else {
            distance
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_ring(half_width: f64, half_height: f64) -> Path64 {
        [
            [-half_width, -half_height],
            [half_width, -half_height],
            [half_width, half_height],
            [-half_width, half_height],
        ]
        .into_iter()
        .map(scaled)
        .collect()
    }

    fn circle(radius: f64) -> Path64 {
        (0..96)
            .map(|i| {
                let theta = TAU * (i as f64) / 96.0;
                scaled([radius * theta.cos(), radius * theta.sin()])
            })
            .collect()
    }

    #[test]
    fn a_distant_wall_leaves_the_circular_offset_unchanged() {
        let domain = vec![box_ring(25.0, 25.0)];
        let cleared = vec![circle(5.0)];
        let front = offset(&cleared, -2.0, EndType::Polygon);
        assert_eq!(
            rings(&domain, &cleared, 3.0, 1.0, 1.0),
            intersect_64(&front, &domain, FillRule::NonZero)
        );
    }

    #[test]
    fn the_near_wall_blend_changes_the_ring_within_local_reach() {
        let domain = vec![box_ring(12.0, 10.0)];
        let cleared = vec![circle(9.5)];
        let front = offset(&cleared, -2.0, EndType::Polygon);
        let blended = rings(&domain, &cleared, 3.0, 1.0, 1.0);
        assert_eq!(blended.len(), 1);
        assert!(Region::indexed(&blended).contains([0.0, 0.0]));
        assert_ne!(blended, intersect_64(&front, &domain, FillRule::NonZero));
        assert!(difference_64(&blended, &domain, FillRule::NonZero).is_empty());

        let outer = offset(&cleared, -1.5 + SAG, EndType::Polygon);
        let inner = offset(&cleared, -2.5 - SAG, EndType::Polygon);
        assert!(difference_64(&blended, &outer, FillRule::NonZero).is_empty());
        assert!(difference_64(&inner, &blended, FillRule::NonZero).is_empty());
    }
}
