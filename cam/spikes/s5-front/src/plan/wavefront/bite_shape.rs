//! Stock shape constraints shared by the bite sweep and cleanup trials.

use std::{cell::RefCell, ops::Range};

use crate::section::Point;

use super::super::geometry::{add, dot, left, scale, sub, unit};
use super::bite_mask::Mask;

pub(super) struct Shape {
    radius: f64,
    aim: f64,
    width: f64,
    origin: Point,
    order: Option<([f64; 2], f64)>,
    disc: ThicknessDisc,
    baseline: RefCell<Option<(u64, Vec<Cell>)>>,
}

impl Shape {
    pub(super) fn new(mask: &Mask, radius: f64, aim_rad: f64) -> Self {
        let origin = mask.centroid();
        let width = radius * (1.0 - aim_rad.cos());
        Self {
            radius,
            aim: aim_rad.to_degrees(),
            width,
            origin,
            order: ordering(mask, origin),
            disc: ThicknessDisc::new(radius / (8.0 * mask.pitch())),
            baseline: RefCell::new(None),
        }
    }

    /// Reserve the narrow end for last. Exact swept travel still orders
    /// stations within each bite-width slice.
    pub(super) fn stage(&self, p: Point) -> usize {
        self.order.map_or(0, |(axis, start)| {
            ((dot(sub(p, self.origin), axis) - start) / self.width.max(self.radius / 64.0)).floor()
                as usize
        })
    }

    /// Use a smaller radial bite when two equal steps can finish this bank.
    /// When one regular step would leave a strip, this instead guides the
    /// search toward a single wider bite. The load ceiling stays unchanged.
    pub(super) fn aim_degrees(&self, mask: &Mask, pose: Point, heading: Point) -> f64 {
        let Some(depth) = self.depth_ahead(mask, pose, heading) else {
            return self.aim;
        };
        if (1.25 * self.width..=2.0 * self.width).contains(&depth) {
            return self.angle(depth / 2.0);
        }
        if (self.width..self.width + self.radius / 4.0).contains(&depth) {
            return self.angle(depth);
        }
        self.aim
    }

    /// If widening fails, leave at least a whole ordinary bite worth of
    /// stock rather than clipping just enough to keep a thin remnant.
    pub(super) fn narrow_aim_degrees(
        &self,
        mask: &Mask,
        pose: Point,
        heading: Point,
    ) -> Option<f64> {
        let depth = self.depth_ahead(mask, pose, heading)?;
        let reserve = self.width.max(self.radius / 4.0);
        let width = depth - reserve;
        (width > mask.pitch() && width < self.width).then(|| self.angle(width))
    }

    fn angle(&self, width: f64) -> f64 {
        (1.0 - width / self.radius)
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees()
    }

    fn depth_ahead(&self, mask: &Mask, pose: Point, heading: Point) -> Option<f64> {
        let heading = unit(heading);
        if heading == [0.0, 0.0] || mask.len() == 0 || self.width <= mask.pitch() {
            return None;
        }
        let inward = scale(left(heading), -1.0);
        let pitch = mask.pitch();
        let samples = ((2.0 * self.width + self.radius / 4.0) / pitch).ceil() as usize;
        let material = |offset: f64| {
            let start = add(pose, scale(heading, offset));
            let face = (self.radius * self.radius - offset * offset).sqrt();
            let occupied = |i: usize| {
                mask.occupied(add(start, scale(inward, face + (i as f64 + 0.5) * pitch)))
            };
            // The raster can place the first uncut stock centre half a
            // cell off the ideal circle. Cross at most that phase error.
            let Some(first) = (0..samples.min(2)).find(|&i| occupied(i)) else {
                return 0;
            };
            first + (first..samples).take_while(|&i| occupied(i)).count()
        };
        let mut depths = [-1.0, 0.0, 1.0].map(|i| material(i * self.radius / 16.0));
        depths.sort_unstable();
        (depths[1] > 0 && depths[1] < samples).then(|| depths[1] as f64 * pitch)
    }

    /// Use the evaluator's connected-piece convention on the bite target:
    /// every newly thin component must admit a disc of diameter R/4.
    /// Residue which was already thin and remains untouched is carried on.
    pub(super) fn leaves_strip(&self, before: &Mask, after: &Mask) -> bool {
        if after.len() == 0 || after.fingerprint() == before.fingerprint() {
            return false;
        }
        let after_thin = thin_cells(after, &self.disc);
        if after_thin.is_empty() {
            return false;
        }
        let mut baseline = self.baseline.borrow_mut();
        if baseline
            .as_ref()
            .is_none_or(|(key, _)| *key != before.fingerprint())
        {
            *baseline = Some((before.fingerprint(), thin_cells(before, &self.disc)));
        }
        baseline.as_ref().is_some_and(|(_, before_thin)| {
            after_thin
                .iter()
                .any(|cell| before_thin.binary_search(cell).is_err())
                || after_thin.len() < before_thin.len()
                    && after_thin.iter().any(|cell| {
                        // The current cut may erase a pre-existing thin
                        // component altogether. It must not shave a piece
                        // from that component and leave a smaller remnant.
                        touches_removed_thin(*cell, before_thin, &after_thin)
                    })
        })
    }

    /// Admit only a connector whose two actual turns meet the cutter's R/4
    /// curvature limit. These checks supplement the stock certificate.
    pub(super) fn can_join(&self, a: Point, b: Point, c: Point, d: Point) -> bool {
        let out = sub(b, a);
        let connector = sub(c, b);
        let next = sub(d, c);
        let length = dot(connector, connector).sqrt();
        if length > self.radius / 16.0 {
            return false;
        }
        let allows = |u: Point, v: Point| {
            let step = dot(u, u).sqrt().min(dot(v, v).sqrt());
            step > 0.0
                && dot(unit(u), unit(v)) + 1e-10
                    >= (2.0 * (2.0 * step / self.radius).min(1.0).asin()).cos()
        };
        if length <= 1e-10 {
            allows(out, next)
        } else {
            allows(out, connector) && allows(connector, next)
        }
    }
}

/// Determine the local sweep direction only for a clearly tapered patch.
/// Use occupancy at the two ends of its major axis to choose the wide end.
fn ordering(mask: &Mask, origin: Point) -> Option<(Point, f64)> {
    let [xx, xy, yy] = mask.points().fold([0.0; 3], |[xx, xy, yy], p| {
        let [x, y] = sub(p, origin);
        [xx + x * x, xy + x * y, yy + y * y]
    });
    if (xx - yy).hypot(2.0 * xy) <= 0.10 * (xx + yy) {
        return None;
    }
    let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
    let (s, c) = angle.sin_cos();
    let axis = [c, s];
    let projection = |p| dot(sub(p, origin), axis);
    let (lo, hi) = mask
        .points()
        .map(projection)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
            (lo.min(x), hi.max(x))
        });
    let band = (hi - lo) / 4.0;
    let (near, far) = mask
        .points()
        .map(projection)
        .fold((0, 0), |(near, far), x| {
            (
                near + usize::from(x <= lo + band),
                far + usize::from(x >= hi - band),
            )
        });
    if near.abs_diff(far) <= (near + far) / 16 {
        None
    } else if near > far {
        Some((axis, lo))
    } else {
        Some((scale(axis, -1.0), -hi))
    }
}

#[derive(Clone)]
struct Span {
    x: Range<isize>,
}

struct Row {
    y: isize,
    runs: Range<usize>,
}

fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        let previous = parents[i];
        parents[i] = parents[previous];
        i = previous;
    }
    i
}

struct ThicknessDisc {
    spans: Vec<(isize, isize, isize)>,
    left: isize,
    right: isize,
}

impl ThicknessDisc {
    fn new(radius: f64) -> Self {
        let mut spans: Vec<_> = (((0.5 - radius).ceil() as isize)
            ..=((0.5 + radius).floor() as isize))
            .map(|y| {
                let half = (radius * radius - (y as f64 - 0.5).powi(2)).max(0.0).sqrt();
                (
                    y,
                    (half - 0.5).floor() as isize,
                    (half + 0.5).floor() as isize,
                )
            })
            .collect();
        spans.sort_unstable_by(|a, b| (b.0 - 1).abs().cmp(&(a.0 - 1).abs()));
        Self {
            spans,
            left: (radius - 0.5).floor() as isize,
            right: (radius + 0.5).floor() as isize,
        }
    }

    fn fits(&self, runs: &[Span], rows: &[Row], y: isize, span: &Range<isize>) -> bool {
        let mut x = span.start + self.left;
        let end = span.end - self.right;
        'centres: while x < end {
            for &(dy, left, right) in &self.spans {
                let row = rows.partition_point(|r| r.y < y + dy);
                let Some(row) = rows.get(row).filter(|r| r.y == y + dy) else {
                    return false;
                };
                let row = &runs[row.runs.clone()];
                let first = row.partition_point(|r| r.x.end <= x + right);
                let Some(candidate) = row.get(first) else {
                    return false;
                };
                if candidate.x.start + left > x {
                    x = candidate.x.start + left;
                    continue 'centres;
                }
            }
            return true;
        }
        false
    }
}

type Cell = [isize; 2];

fn touches_removed_thin([y, x]: Cell, before: &[Cell], after: &[Cell]) -> bool {
    // Subtraction cannot make a thin component thick. Thus a missing
    // former thin neighbour has been cut or was outside the current mask.
    [[y, x - 1], [y, x + 1], [y - 1, x], [y + 1, x]]
        .into_iter()
        .any(|next| before.binary_search(&next).is_ok() && after.binary_search(&next).is_err())
}

fn thin_cells(mask: &Mask, disc: &ThicknessDisc) -> Vec<Cell> {
    let mut rows = Vec::<Row>::new();
    let mut runs = Vec::<Span>::new();
    for point in mask.points() {
        let [x, y] = mask.lattice_point(point);
        let new_row = rows.last().is_none_or(|r| r.y != y);
        if new_row {
            rows.push(Row {
                y,
                runs: runs.len()..runs.len(),
            });
        }
        if !new_row && let Some(last) = runs.last_mut().filter(|r| r.x.end == x) {
            last.x.end = x + 1;
        } else {
            runs.push(Span { x: x..x + 1 });
            if let Some(last) = rows.last_mut() {
                last.runs.end = runs.len();
            }
        }
    }

    let mut parents: Vec<_> = (0..runs.len()).collect();
    for pair in rows.windows(2).filter(|pair| pair[1].y == pair[0].y + 1) {
        let (mut a, mut b) = (pair[0].runs.start, pair[1].runs.start);
        while a < pair[0].runs.end && b < pair[1].runs.end {
            if runs[a].x.start < runs[b].x.end && runs[b].x.start < runs[a].x.end {
                let [x, y] = [root(&mut parents, a), root(&mut parents, b)];
                parents[x.max(y)] = x.min(y);
            }
            if runs[a].x.end < runs[b].x.end {
                a += 1;
            } else {
                b += 1;
            }
        }
    }

    let mut thick = vec![false; runs.len()];
    for row in &rows {
        for i in row.runs.clone() {
            let component = root(&mut parents, i);
            if !thick[component] {
                thick[component] = disc.fits(&runs, &rows, row.y, &runs[i].x);
            }
        }
    }
    let mut thin = Vec::new();
    for row in &rows {
        for i in row.runs.clone() {
            let component = root(&mut parents, i);
            if !thick[component] {
                thin.extend(runs[i].x.clone().map(|x| [row.y, x]));
            }
        }
    }
    thin
}
