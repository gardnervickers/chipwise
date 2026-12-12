//! Normalize parameter spans once. Parity and boundary distance must see
//! the very same segment, including the copy of it adjacent to the query.
use super::{FaceError, NurbsSurface, Trim, UvLoop, geom};
use chipwise_geom::Point2;

#[derive(Debug)]
pub(super) struct TrimDomain {
    pub(super) periods: [Option<f64>; 2],
    origin: Point2,
    span: Point2,
    loops: Vec<Loop>,
    swap: bool,
}

#[derive(Debug)]
struct Loop {
    points: Vec<Point2>,
    periodic_center_y: Option<f64>,
}

impl TrimDomain {
    pub(super) fn new(surface: &NurbsSurface, loops: &[UvLoop]) -> Result<Self, FaceError> {
        let (a, b, c, d) = surface.domain();
        let origin = Point2::new(a, c);
        let span = Point2::new(b - a, d - c);
        if !span.is_finite() || span.min_element() <= 0.0 || loops.is_empty() {
            return Err(FaceError::Unavailable);
        }
        // Same closure test as the STEP reader's closed_spans. Coincident
        // end curves do not imply equal derivatives at the seam.
        let (lo, hi) = surface.control_bounds();
        let tol = 1e-9 * geom::dist(lo, hi).max(1e-300);
        let closed = |along_u: bool| {
            (0..=8).all(|i| {
                let t = i as f64 / 8.;
                let u = a + span.x * t;
                let v = c + span.y * t;
                let (p, q) = if along_u {
                    (surface.value(a, v), surface.value(b, v))
                } else {
                    (surface.value(u, c), surface.value(u, d))
                };
                geom::dist(p, q) <= tol
            })
        };
        let periods = [
            closed(true).then_some(span.x),
            closed(false).then_some(span.y),
        ];
        // Cast along the open direction where possible. Each segment then
        // wraps only across the ray, including a pair of winding band edges.
        let swap = periods[0].is_none() && periods[1].is_some();
        let mut domain = Self {
            periods,
            origin,
            span,
            loops: Vec::new(),
            swap,
        };
        let mut winding = 0i64;
        for raw in loops {
            let mut points: Vec<Point2> = Vec::with_capacity(raw.points.len());
            for &(u, v) in &raw.points {
                let mut p = domain.normalized([u, v]);
                if !p.is_finite() {
                    return Err(FaceError::Unavailable);
                }
                if let Some(&prev) = points.last() {
                    for axis in 0..2 {
                        if periods[axis ^ usize::from(swap)].is_some() {
                            let delta = p[axis] - prev[axis];
                            // Half a turn has two equally short lifts.
                            if (delta - delta.round()).abs() >= 0.5 - 1e-12 {
                                return Err(FaceError::Unsupported);
                            }
                            p[axis] -= delta.round();
                        }
                    }
                }
                points.push(p);
            }
            if points.len() < 2 {
                return Err(FaceError::Unavailable);
            }
            let end = *points.last().unwrap() - points[0];
            let turns = if periods[usize::from(swap)].is_some() {
                end.x.round()
            } else {
                0.
            };
            if end.y.abs() > 1e-8 || (end.x - turns).abs() > 1e-8 || turns.abs() > 1. {
                return Err(FaceError::Unsupported);
            }
            let (lo, hi) = points
                .iter()
                .fold((points[0], points[0]), |(a, b), &p| (a.min(p), b.max(p)));
            // Two isolated samples at opposite ends of a closed parameter
            // cannot distinguish a full turn from a collapsed segment.
            if turns == 0. && (hi - lo).min_element() <= 1e-12 {
                return Err(FaceError::Unsupported);
            }
            let periodic_center_y = if periods.iter().all(Option::is_some) {
                // On a torus there is no canonical outside for winding
                // loops. Only accept loops contained in a single cover.
                if (hi - lo).max_element() >= 1. - 1e-10 {
                    return Err(FaceError::Unsupported);
                }
                Some(lo.y.midpoint(hi.y))
            } else {
                None
            };
            winding += turns.abs() as i64;
            domain.loops.push(Loop {
                points,
                periodic_center_y,
            });
        }
        if winding % 2 != 0 {
            return Err(FaceError::Unsupported);
        }
        Ok(domain)
    }

    fn normalized(&self, uv: [f64; 2]) -> Point2 {
        let p = (Point2::from_array(uv) - self.origin) / self.span;
        if self.swap { Point2::new(p.y, p.x) } else { p }
    }

    pub(super) fn classify(&self, uv: [f64; 2]) -> Result<Trim, FaceError> {
        let point = self.normalized(uv);
        let mut inside = false;
        for Loop {
            points,
            periodic_center_y,
        } in &self.loops
        {
            let mut q = point;
            if let Some(center) = periodic_center_y {
                q.y += (center - q.y).round();
            }
            for pair in points.windows(2) {
                let mut a = pair[0] - q;
                let edge = pair[1] - pair[0];
                if self.periods[usize::from(self.swap)].is_some() {
                    a.x -= (a.x + 0.5 * edge.x).round();
                }
                let b = a + edge;
                let t = if edge.length_squared() == 0. {
                    0.
                } else {
                    (-a.dot(edge) / edge.length_squared()).clamp(0., 1.)
                };
                if (a + t * edge).length_squared() <= 1e-20 {
                    return Ok(Trim::Boundary);
                }
                if (a.x > 0.) != (b.x > 0.) && a.y - a.x * edge.y / edge.x > 0. {
                    inside = !inside;
                }
            }
        }
        inside
            .then_some(Trim::Interior)
            .ok_or(FaceError::OutsideTrim)
    }
}
