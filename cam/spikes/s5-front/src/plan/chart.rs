//! Geometry-attached coordinates for the planar harmonic solver.

use crate::section::{Level, Point, bounds, segments};

use super::{
    fronts_pde::area,
    geometry::{add, distance, dot, left, lerp, scale, sub, unit},
};

// The planar tolerances and margin constants in this spike were calibrated
// in this cutter's millimetres. Similarity testing uses those reference
// units so that doubling the tool and geometry also doubles these margins.
const REFERENCE_TOOL_RADIUS_MM: f64 = 6.0;
const QUANTUM: f64 = 1.0 / (1_u64 << 28) as f64;

#[derive(Clone, Copy)]
pub(super) struct Chart {
    origin: Point,
    x: Point,
    y: Point,
    pub(super) mm_per_unit: f64,
}

impl Chart {
    pub(super) fn from_stock(level: &Level) -> Option<Self> {
        let section = &level.section;
        let rings = &section.stock_polylines;
        let longest = segments(rings)
            .map(|(a, b)| distance(a, b))
            .reduce(f64::max)?;
        let mm_per_unit = level.tool_radius / REFERENCE_TOOL_RADIUS_MM;
        let quantum = QUANTUM * mm_per_unit;
        if !longest.is_finite() || !quantum.is_finite() || longest <= quantum || quantum <= 0.0 {
            return None;
        }
        let stock_centre = mean(rings)?;
        let landmarks: Vec<_> = level
            .before_path
            .last()
            .map(|p| p.xy())
            .into_iter()
            .chain(
                [
                    &section.removable_polylines,
                    &section.protected_polylines,
                    &section.centre_domain_polylines,
                ]
                .into_iter()
                .filter_map(|rings| mean(rings)),
            )
            .collect();
        let mut best = None::<(Vec<f64>, Point, Point)>;
        let mut tied = false;
        let mut stock_axes: Vec<Point> = Vec::new();
        for ring in rings {
            let twice_sign = area(ring).signum();
            if twice_sign == 0.0 {
                continue;
            }
            for (a, b) in segments(std::slice::from_ref(ring))
                .filter(|&(a, b)| distance(a, b) >= longest - quantum)
            {
                let x = scale(unit(sub(b, a)), twice_sign);
                if !stock_axes
                    .iter()
                    .any(|&axis| dot(x, axis).abs() > 1.0 - 1e-8)
                {
                    stock_axes.push(x);
                }
                let midpoint = lerp(a, b, 0.5);
                let mut rank: Vec<_> = landmarks
                    .iter()
                    .flat_map(|&p| {
                        [
                            (distance(p, midpoint) / quantum).round(),
                            (dot(sub(p, midpoint), x).abs() / quantum).round(),
                        ]
                    })
                    .collect();
                rank.extend(
                    landmarks
                        .iter()
                        .map(|&p| -(dot(sub(p, stock_centre), x) / quantum).round()),
                );
                match &best {
                    Some((prior, _, _)) if rank > *prior => {}
                    Some((prior, direction, _)) if rank == *prior => {
                        tied |= distance(*direction, x) > 1e-8;
                    }
                    _ => {
                        best = Some((rank, x, midpoint));
                        tied = false;
                    }
                }
            }
        }
        let (_, mut x, mut anchor) = best?;
        if stock_axes.len() > 2
            && let Some(p) = landmarks
                .iter()
                .find(|&&p| distance(p, stock_centre) > quantum)
        {
            x = unit(sub(*p, stock_centre));
            anchor = stock_centre;
        } else if tied {
            // Geometric ranking exhausted the landmarks. Retain a datum
            // from the stock boundary to break its remaining symmetry, so
            // the sign and seam are carried through a section transform.
            let (a, b) = segments(rings).find(|&(a, b)| distance(a, b) >= longest - quantum)?;
            x = match stock_axes.as_slice() {
                &[_] | &[_, _] => unit(sub(b, a)),
                _ => unit(sub(a, stock_centre)),
            };
            anchor = stock_centre;
        }
        let y = left(x);
        let projected = rings
            .iter()
            .map(|ring| {
                ring.iter()
                    .map(|&p| {
                        let offset = sub(p, anchor);
                        [dot(offset, x), dot(offset, y)]
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let (low, _) = bounds(&projected)?;
        let origin = add(anchor, add(scale(x, low[0]), scale(y, low[1])));
        Some(Self {
            origin,
            x,
            y,
            mm_per_unit,
        })
    }

    pub(super) fn local(self, p: Point) -> Point {
        let offset = sub(p, self.origin);
        [dot(offset, self.x), dot(offset, self.y)].map(|v| {
            // Keep near-half-quantum floating-point roundoff from moving an
            // otherwise corresponding vector boundary to the next lattice.
            ((v / self.mm_per_unit / QUANTUM + 0.5 + 1e-5).floor()) * QUANTUM
        })
    }

    pub(super) fn world(self, p: Point) -> Point {
        add(
            self.origin,
            scale(
                add(scale(self.x, p[0]), scale(self.y, p[1])),
                self.mm_per_unit,
            ),
        )
    }

    pub(super) fn section(self, level: &Level) -> Level {
        let mut level = level.clone();
        let section = &mut level.section;
        for p in [
            &mut section.stock_polylines,
            &mut section.removable_polylines,
            &mut section.centre_domain_polylines,
            &mut section.wall_offset_polylines,
            &mut section.protected_polylines,
        ]
        .into_iter()
        .chain(section.approach_stock_polylines.iter_mut())
        .flatten()
        .flatten()
        .chain(section.edges.iter_mut().flat_map(|edge| &mut edge.points))
        {
            *p = self.local(*p);
        }
        for p in &mut level.before_path {
            [p.x, p.y] = self.local(p.xy());
            p.z_chart_depth /= self.mm_per_unit;
        }
        level.top /= self.mm_per_unit;
        level.depth /= self.mm_per_unit;
        level.tool_radius /= self.mm_per_unit;
        level.stepover /= self.mm_per_unit;
        level
    }
}

fn mean(rings: &[Vec<Point>]) -> Option<Point> {
    let mut points = rings.iter().flatten();
    let &first = points.next()?;
    let (sum, count) = points.fold(([0.0; 2], 1), |(sum, n), &p| {
        (add(sum, sub(p, first)), n + 1)
    });
    Some(add(first, scale(sum, 1.0 / count as f64)))
}
