//! A stock-attached lattice in reference-cutter units. The stock seam is
//! carried by the section transform, including when a mirror restores winding.

use crate::section::{Level, PathPoint, Point};

use super::{dot, motion::lerp};

const REFERENCE_RADIUS: f64 = 6.0;
// Suppress coordinate roundoff well below both the raster pitch and the
// geometric verifier's tolerance.
pub(super) const QUANTUM: f64 = 1.0 / (1_u64 << 26) as f64;

#[derive(Clone, Copy)]
pub(crate) struct Frame {
    origin: Point,
    x: Point,
    y: Point,
    pub(super) mm_per_unit: f64,
    pub(super) reflected: bool,
    quantum: f64,
}

impl Frame {
    pub(crate) fn new(level: &Level, path: &[PathPoint]) -> Result<Self, String> {
        level.validate(path)?;
        let section = &level.section;
        let rings = [
            &section.stock_polylines,
            &section.removable_polylines,
            &section.protected_polylines,
            &section.centre_domain_polylines,
        ];
        let ring = rings.into_iter().flatten().next();
        let origin = ring
            .and_then(|r| r.first().copied())
            .or_else(|| path.first().map(|p| p.xy()))
            .unwrap_or_default();
        let mm_per_unit = level.tool_radius / REFERENCE_RADIUS;
        let offset = |p: Point| {
            [
                (p[0] - origin[0]) / mm_per_unit,
                (p[1] - origin[1]) / mm_per_unit,
            ]
        };
        let witnesses = || {
            // The two seam neighbours are used as an unordered pair. Ring
            // starts and motion order survive the input twin transformations.
            rings
                .into_iter()
                .flatten()
                .filter_map(|r| {
                    let &a = r.first()?;
                    let sum = r
                        .iter()
                        .map(|&p| offset(p))
                        .fold([0.0; 2], |s, p| [s[0] + p[0], s[1] + p[1]]);
                    Some([offset(a), sum.map(|v| v / r.len() as f64)])
                })
                .flatten()
                .chain(path.iter().map(|p| offset(p.xy())))
        };
        let seam_axis = ring.and_then(|r| {
            let a = r.iter().copied().map(offset).find(|p| norm(*p) > QUANTUM)?;
            let b = r
                .iter()
                .rev()
                .copied()
                .map(offset)
                .find(|p| norm(*p) > QUANTUM)?;
            let diff = norm(a) - norm(b);
            Some(if diff.abs() <= QUANTUM {
                lerp(a, b, 0.5)
            } else if diff > 0.0 {
                a
            } else {
                b
            })
        });
        let axis = seam_axis
            .into_iter()
            .chain(witnesses())
            .find(|p| norm(*p) > QUANTUM)
            .unwrap_or([1.0, 0.0]);
        let x = axis.map(|v| v / norm(axis));
        let mut y = [-x[1], x[0]];
        let reflected =
            witnesses()
                .map(|p| dot(p, y))
                .find(|v| v.abs() > QUANTUM)
                .map_or_else(
                    || {
                        // If the ordered landmarks are collinear, compare the
                        // two projections as vertex sets. A true tie can use
                        // either sign because the measured geometry is symmetric.
                        rings
                            .into_iter()
                            .find_map(|rings| {
                                let project = |sign: f64| {
                                    let mut points: Vec<_> = rings
                                        .iter()
                                        .flatten()
                                        .map(|&p| {
                                            let d = offset(p);
                                            [snap(dot(d, x)), snap(sign * dot(d, y))]
                                        })
                                        .collect();
                                    points.sort_by(|a, b| {
                                        a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1]))
                                    });
                                    points
                                };
                                let positive = project(1.0);
                                let negative = project(-1.0);
                                positive.iter().zip(&negative).find(|(a, b)| a != b).map(
                                    |(a, b)| {
                                        a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])).is_gt()
                                    },
                                )
                            })
                            .unwrap_or(false)
                    },
                    |v| v < 0.0,
                );
        if reflected {
            y = y.map(|v| -v);
        }
        if !(mm_per_unit > 0.0 && x.into_iter().chain(y).all(f64::is_finite)) {
            return Err("unsupported evaluator chart scale or axis".into());
        }
        Ok(Self {
            origin,
            x,
            y,
            mm_per_unit,
            reflected,
            quantum: QUANTUM,
        })
    }

    pub(crate) fn intrinsic(origin: Point, x: Point, mm_per_unit: f64, quantum: f64) -> Self {
        Self {
            origin,
            x,
            y: [-x[1], x[0]],
            mm_per_unit,
            reflected: false,
            quantum,
        }
    }

    pub(crate) fn local(self, p: Point) -> Point {
        if self.quantum != QUANTUM {
            let offset = [p[0] - self.origin[0], p[1] - self.origin[1]];
            return [dot(offset, self.x), dot(offset, self.y)]
                .map(|value| (value / self.mm_per_unit / self.quantum).round() * self.quantum);
        }
        let d = [
            (p[0] - self.origin[0]) / self.mm_per_unit,
            (p[1] - self.origin[1]) / self.mm_per_unit,
        ];
        [dot(d, self.x), dot(d, self.y)].map(snap)
    }

    pub(super) fn world(self, p: Point) -> Point {
        std::array::from_fn(|i| self.origin[i] + self.mm_per_unit * self.vector(p)[i])
    }

    pub(super) fn vector(self, p: Point) -> Point {
        std::array::from_fn(|i| p[0] * self.x[i] + p[1] * self.y[i])
    }

    pub(super) fn local_path_point(self, point: PathPoint, depth: f64) -> PathPoint {
        let [x, y] = self.local(point.xy());
        PathPoint {
            x,
            y,
            kind: point.kind,
            z_chart_depth: snap((point.z_chart_depth - depth) / self.mm_per_unit),
        }
    }

    pub(super) fn inputs(
        self,
        level: &Level,
        path: &[PathPoint],
    ) -> Result<(Level, Vec<PathPoint>), String> {
        let mut local = level.clone();
        let section = &mut local.section;
        section.scale_approximation(self.mm_per_unit.recip());
        for rings in [
            &mut section.stock_polylines,
            &mut section.removable_polylines,
            &mut section.protected_polylines,
            &mut section.centre_domain_polylines,
            &mut section.wall_offset_polylines,
        ]
        .into_iter()
        .chain(section.approach_stock_polylines.iter_mut())
        {
            for ring in rings {
                for p in ring.iter_mut() {
                    *p = self.local(*p);
                }
                if self.reflected {
                    // Match the input winding convention while retaining seam.
                    ring[1..].reverse();
                }
            }
        }
        for point in section.edges.iter_mut().flat_map(|edge| &mut edge.points) {
            *point = self.local(*point);
        }
        let path: Vec<_> = path
            .iter()
            .map(|&point| self.local_path_point(point, level.depth))
            .collect();
        local.before_path.clear();
        local.top = level.stepdown() / self.mm_per_unit;
        local.depth = 0.0;
        local.tool_radius = REFERENCE_RADIUS;
        local.stepover /= self.mm_per_unit;
        local.validate(&path)?;
        Ok((local, path))
    }
}

fn norm(p: Point) -> f64 {
    p[0].hypot(p[1])
}

fn snap(value: f64) -> f64 {
    ((value / QUANTUM + 0.5 + 1e-5).floor()) * QUANTUM
}
