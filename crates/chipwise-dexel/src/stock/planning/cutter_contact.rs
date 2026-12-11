//! Intersection of translated flat cutters with the native dexel intervals.

use chipwise_trig::hypot;
use rayon::prelude::*;

use super::{
    Component, PlanningStock, Point, ProfileSlab, Range, SlabRadius, Sweep, UNCUT, axes, ray_point,
};

/// A fixed-axis flat cutter swept between two part-frame tips.
#[derive(Clone, Copy, Debug)]
pub struct FlatCutterSweep {
    pub from: Point,
    pub to: Point,
    pub axis: Point,
    pub radius_mm: f64,
    pub flute_mm: f64,
    /// Allowed penetration, applied equally to the cylindrical side and caps.
    pub tolerance_mm: f64,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct CutterColumnAudit {
    pub columns_tested: usize,
    pub verdict: CutterColumnVerdict,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub enum CutterColumnVerdict {
    Clear,
    Contact {
        /// A native dexel point within both live material and the cutter sweep.
        point: Point,
        /// Fraction of the move at which the cutter contains this point.
        fraction: f64,
        /// Certified lower bound on penetration at this column, in mm.
        depth_mm: f64,
    },
    Unresolved,
}

impl CutterColumnAudit {
    pub fn unresolved() -> Self {
        Self {
            columns_tested: 0,
            verdict: CutterColumnVerdict::Unresolved,
        }
    }
}

impl PlanningStock {
    /// Check every native ray in the sweep's projected bounds, on all three
    /// grids. Only uncut ray intervals decide contact; no boundary is meshed.
    ///
    /// An axis along no grid axis is answered by [Self::audit_tilted_cutter].
    pub fn audit_flat_cutter(&self, motion: FlatCutterSweep) -> CutterColumnAudit {
        let Some(spindle) = motion.axis.iter().position(|v| v.abs() == 1.0) else {
            return self.audit_tilted_cutter(motion);
        };
        let FlatCutterSweep {
            from,
            to,
            axis,
            radius_mm,
            flute_mm,
            tolerance_mm,
        } = motion;
        if (0..3).any(|i| i != spindle && axis[i] != 0.0)
            || !from.into_iter().chain(to).all(f64::is_finite)
            || !radius_mm.is_finite()
            || radius_mm <= 0.0
            || !flute_mm.is_finite()
            || flute_mm <= 0.0
            || !tolerance_mm.is_finite()
            || tolerance_mm <= 0.0
        {
            return CutterColumnAudit::unresolved();
        }
        let grid = self.stock.grid;
        // Contact is decided on ray centre lines. A cutter no wider than a
        // transverse cell diagonal can stand between them, inside stock that
        // no centre line reports.
        let (u, v) = axes(spindle);
        if radius_mm - tolerance_mm <= hypot(grid.pitch[u], grid.pitch[v]) / 2.0 {
            return CutterColumnAudit::unresolved();
        }
        let cap = flute_mm * axis[spindle];
        let axial = Range::new(cap.min(0.0), cap.max(0.0));
        let pad = super::clearance::cylinder_roundoff(grid, from, to, radius_mm + flute_mm);
        let lo = std::array::from_fn(|i| {
            from[i].min(to[i]) - pad + if i == spindle { axial.low } else { -radius_mm }
        });
        let hi = std::array::from_fn(|i| {
            from[i].max(to[i]) + pad + if i == spindle { axial.high } else { radius_mm }
        });
        let delta = std::array::from_fn(|i| to[i] - from[i]);
        if !lo.into_iter().chain(hi).chain(delta).all(f64::is_finite) || pad >= tolerance_mm {
            return CutterColumnAudit::unresolved();
        }
        let mut result = CutterColumnAudit {
            columns_tested: 0,
            verdict: CutterColumnVerdict::Clear,
        };
        if (0..3).any(|i| lo[i] > grid.max[i] || hi[i] < grid.min[i]) {
            return result;
        }
        let first = grid.coord_index(lo);
        let last = grid.coord_index(hi);
        let column = |axis: usize, row: usize, col: usize| -> Column {
            let (u, _) = axes(axis);
            let ray = &self.stock.rays[axis][col + grid.dims[u] * row];
            let Some(material) = ray.material else {
                return Column::Clear;
            };
            if material.high < lo[axis] || material.low > hi[axis] {
                return Column::Clear;
            }
            let mut point = ray_point(grid, axis, col, row);
            let relative = std::array::from_fn(|i| point[i] - from[i]);
            let section = |inset| {
                let r = radius_mm - inset;
                let slab = Range::new(axial.low + inset, axial.high - inset);
                if r <= 0.0 || slab.low >= slab.high {
                    return None;
                }
                let range = cylinder_section(spindle, axis, relative, delta, r, slab)?;
                Some(Range::new(range.low + from[axis], range.high + from[axis]))
            };
            let Some(outer) = section(tolerance_mm - pad) else {
                return Column::Clear;
            };
            let voted = |range: Range| self.voted(axis, col, row, range);
            if voted(outer).is_none() {
                return Column::Clear;
            }
            if let Some(mut inner) =
                section(tolerance_mm + pad).filter(|range| voted(*range).is_some())
            {
                // Tighten the lower bound at this first witnessed
                // column. Keep the interval that certified that bound.
                let mut low = tolerance_mm;
                let mut high = radius_mm.min(flute_mm / 2.0);
                while high - low > tolerance_mm {
                    let depth = low.midpoint(high);
                    if depth <= low || depth >= high {
                        break;
                    }
                    if let Some(range) =
                        section(depth + pad).filter(|range| voted(*range).is_some())
                    {
                        low = depth;
                        inner = range;
                    } else {
                        high = depth;
                    }
                }
                if let Some(overlap) = voted(inner) {
                    point[axis] = overlap.low.midpoint(overlap.high);
                    // Clamp the planar closest approach to the part
                    // of the move where the flute spans this column point.
                    let Some(window) = times(point[spindle] - from[spindle], delta[spindle], axial)
                    else {
                        return Column::Unresolved;
                    };
                    let (a, b) = axes(spindle);
                    let speed = hypot(delta[a], delta[b]);
                    let fraction = if speed == 0.0 {
                        window.low.midpoint(window.high)
                    } else {
                        let along = (point[a] - from[a]) * (delta[a] / speed)
                            + (point[b] - from[b]) * (delta[b] / speed);
                        (along / speed).clamp(window.low, window.high)
                    };
                    return Column::Contact(CutterColumnVerdict::Contact {
                        point,
                        fraction,
                        depth_mm: low,
                    });
                }
            }
            // A column between the two roundoff bounds cannot certify
            // clearance. Keep searching for a definite contact.
            Column::Unresolved
        };
        // Columns are tested in parallel and read in the order of one pass:
        // by axis, then row, then column. The first contact in that order is
        // the witness, as if the pass had stopped there.
        let spans: [[usize; 2]; 3] = std::array::from_fn(|axis| {
            let (u, v) = axes(axis);
            [last[u] - first[u] + 1, last[v] - first[v] + 1]
        });
        let starts = spans.map(|[columns, rows]| columns * rows);
        let total: usize = starts.iter().sum();
        let outcomes: Vec<Column> = (0..total)
            .into_par_iter()
            .with_min_len(256)
            .map(|mut index| {
                let mut axis = 0;
                while index >= starts[axis] {
                    index -= starts[axis];
                    axis += 1;
                }
                let (u, v) = axes(axis);
                let [columns, _] = spans[axis];
                column(axis, first[v] + index / columns, first[u] + index % columns)
            })
            .collect();
        for (index, outcome) in outcomes.into_iter().enumerate() {
            match outcome {
                Column::Clear => {}
                Column::Unresolved => result.verdict = CutterColumnVerdict::Unresolved,
                Column::Contact(verdict) => {
                    return CutterColumnAudit {
                        columns_tested: index + 1,
                        verdict,
                    };
                }
            }
        }
        result.columns_tested = total;
        result
    }
}

impl PlanningStock {
    /// [Self::audit_flat_cutter] for a tool axis along no grid axis. Each
    /// native ray meets the swept cylinder where the sweep that commits cut
    /// with says it does, so a cylinder at the radius a commit cut to meets
    /// that cut's wall on its surface, and only stock deeper than the
    /// tolerance counts. Only uncut ray intervals decide contact.
    pub fn audit_tilted_cutter(&self, motion: FlatCutterSweep) -> CutterColumnAudit {
        let FlatCutterSweep {
            from,
            to,
            axis,
            radius_mm,
            flute_mm,
            tolerance_mm,
        } = motion;
        let length = axis.iter().map(|v| v * v).sum::<f64>().sqrt();
        if !from.into_iter().chain(to).chain(axis).all(f64::is_finite)
            || (length - 1.0).abs() > 1e-9
            || !radius_mm.is_finite()
            || radius_mm <= 0.0
            || !flute_mm.is_finite()
            || flute_mm <= 0.0
            || !tolerance_mm.is_finite()
            || tolerance_mm <= 0.0
        {
            return CutterColumnAudit::unresolved();
        }
        let grid = self.stock.grid;
        // Contact is decided on ray centre lines. A cutter no wider than a
        // cell diagonal across any ray direction can stand between them.
        let diagonal = (0..3)
            .map(|axis| {
                let (u, v) = axes(axis);
                hypot(grid.pitch[u], grid.pitch[v]) / 2.0
            })
            .fold(0.0, f64::max);
        if radius_mm - tolerance_mm <= diagonal {
            return CutterColumnAudit::unresolved();
        }
        let pad = super::clearance::cylinder_roundoff(grid, from, to, radius_mm + flute_mm);
        if pad >= tolerance_mm {
            return CutterColumnAudit::unresolved();
        }
        // The cutter with `inset` taken off its side and both ends.
        let swept = |inset: f64| {
            let radius = radius_mm - inset;
            let layer = ProfileSlab {
                z: [inset, flute_mm - inset],
                radius: SlabRadius::Linear {
                    low: radius,
                    high: radius,
                },
                component: Component::Cutter,
            }
            .layer()
            .ok()?;
            let pose = |tip| chipwise_geom::array::Pose { tip, axis };
            Some(Sweep::new(pose(from), pose(to), axis, layer))
        };
        let Some(outer) = swept(tolerance_mm - pad) else {
            return CutterColumnAudit::unresolved();
        };
        let inner = swept(tolerance_mm + pad);
        let mut result = CutterColumnAudit {
            columns_tested: 0,
            verdict: CutterColumnVerdict::Clear,
        };
        let (lo, hi) = (outer.min, outer.max);
        if (0..3).any(|i| lo[i] > grid.max[i] || hi[i] < grid.min[i]) {
            return result;
        }
        let first = grid.coord_index(lo);
        let last = grid.coord_index(hi);
        for axis in 0..3 {
            let (u, v) = axes(axis);
            let limits = Range::new(grid.min[axis], grid.max[axis]);
            let (outer_ray, inner_ray) = (outer.along(axis), inner.as_ref().map(|s| s.along(axis)));
            for row in first[v]..=last[v] {
                for col in first[u]..=last[u] {
                    result.columns_tested += 1;
                    let ray = &self.stock.rays[axis][col + grid.dims[u] * row];
                    let Some(material) = ray.material else {
                        continue;
                    };
                    if material.high < lo[axis] || material.low > hi[axis] {
                        continue;
                    }
                    let mut point = ray_point(grid, axis, col, row);
                    let Some(range) = outer_ray.at(point, limits) else {
                        continue;
                    };
                    if self.voted(axis, col, row, range).is_none() {
                        continue;
                    }
                    let deep = inner_ray
                        .as_ref()
                        .and_then(|inner| inner.at(point, limits))
                        .and_then(|range| self.voted(axis, col, row, range));
                    if let Some(mut overlap) = deep {
                        // Tighten the lower bound at this first witnessed
                        // column, as the grid-axis audit does. Keep the
                        // sweep and interval that certified that bound.
                        let mut deepest = None;
                        let mut low = tolerance_mm;
                        let mut high = radius_mm.min(flute_mm / 2.0);
                        while high - low > tolerance_mm {
                            let depth = low.midpoint(high);
                            if depth <= low || depth >= high {
                                break;
                            }
                            let tighter = swept(depth + pad).and_then(|sweep| {
                                let range = sweep.along(axis).at(point, limits)?;
                                Some((sweep, self.voted(axis, col, row, range)?))
                            });
                            if let Some((sweep, range)) = tighter {
                                (low, deepest, overlap) = (depth, Some(sweep), range);
                            } else {
                                high = depth;
                            }
                        }
                        point[axis] = overlap.low.midpoint(overlap.high);
                        let fraction = deepest
                            .as_ref()
                            .or(inner.as_ref())
                            .and_then(|sweep| sweep.first_contact(point))
                            .unwrap_or(0.0)
                            .clamp(0.0, 1.0);
                        result.verdict = CutterColumnVerdict::Contact {
                            point,
                            fraction,
                            depth_mm: low,
                        };
                        return result;
                    }
                    // Stock between the two roundoff bounds cannot certify
                    // clearance. Keep searching for a definite contact.
                    result.verdict = CutterColumnVerdict::Unresolved;
                }
            }
        }
        result
    }
}

impl PlanningStock {
    /// The first part of `range`, on the ray along `axis` through column
    /// (`col`, `row`), that the stock holds as material: the ray is uncut
    /// there, and the rays across it through the same cells give it the
    /// majority [SweptStock::contains] counts. Stock on this ray alone, that
    /// the rays across it call removed, is not material.
    fn voted(&self, axis: usize, col: usize, row: usize, range: Range) -> Option<Range> {
        let grid = self.stock.grid;
        let (u, v) = axes(axis);
        let ray = &self.stock.rays[axis][col + grid.dims[u] * row];
        let across = [grid.coordinate(u, col), grid.coordinate(v, row)];
        // The cell along the ray a coordinate falls in, as a point's
        // material picks its rays.
        let cell = |at: f64| {
            (((at - grid.min[axis]) / grid.pitch[axis]) as usize).min(grid.dims[axis] - 1)
        };
        let first = ray.intervals.partition_upper(|end| end <= range.low);
        for interval in ray
            .intervals
            .from(first)
            .take_while(|interval| interval.range.low < range.high)
            .filter(|interval| interval.source == UNCUT)
        {
            let overlap = Range::new(
                interval.range.low.max(range.low),
                interval.range.high.min(range.high),
            );
            if overlap.high <= overlap.low {
                continue;
            }
            for index in cell(overlap.low)..=cell(overlap.high) {
                let low = grid.min[axis] + grid.pitch[axis] * index as f64;
                let part = Range::new(
                    overlap.low.max(low),
                    overlap.high.min(low + grid.pitch[axis]),
                );
                if part.high <= part.low {
                    continue;
                }
                let votes = [
                    self.stock.rays[u][row + grid.dims[v] * index].at(across[0]),
                    self.stock.rays[v][index + grid.dims[axis] * col].at(across[1]),
                ];
                let present = votes.iter().filter(|vote| vote.is_some()).count();
                let removed = votes
                    .iter()
                    .filter(|vote| vote.is_some_and(|source| source != UNCUT))
                    .count();
                if present >= 1 && removed < 2 {
                    return Some(part);
                }
            }
        }
        None
    }
}

/// What one ray column says about a cutter sweep.
enum Column {
    Clear,
    Unresolved,
    Contact(CutterColumnVerdict),
}

/// Sweep time for which a translated interval contains a query coordinate.
/// No small-motion cutoff: a nonzero translation can cross a thin interval.
fn times(query: f64, speed: f64, band: Range) -> Option<Range> {
    if speed == 0.0 {
        return (query >= band.low && query <= band.high).then_some(Range::new(0.0, 1.0));
    }
    let a = (query - band.low) / speed;
    let b = (query - band.high) / speed;
    let lo = a.min(b).max(0.0);
    let hi = a.max(b).min(1.0);
    (lo <= hi).then_some(Range::new(lo, hi))
}

/// Intersect a dexel centreline with a Cartesian swept cylinder. Use local
/// coordinates at the first tip. The axial dexel clips travel to the disk.
/// A transverse dexel clips travel to its height, then slices the resulting
/// planar capsule into its two end disks and straight sides.
fn cylinder_section(
    spindle: usize,
    ray: usize,
    p: Point,
    d: Point,
    radius: f64,
    slab: Range,
) -> Option<Range> {
    if ray == spindle {
        let (u, v) = axes(spindle);
        let length = hypot(d[u], d[v]);
        let (a, b) = if length == 0.0 {
            (hypot(p[u], p[v]) <= radius).then_some((0.0, 1.0))?
        } else {
            let ux = d[u] / length;
            let uy = d[v] / length;
            let radial = p[u].mul_add(uy, -p[v] * ux).abs();
            if radial > radius {
                return None;
            }
            let along = p[u].mul_add(ux, p[v] * uy);
            let half = ((radius - radial) * (radius + radial)).sqrt();
            let first = ((along - half) / length).max(0.0);
            let last = ((along + half) / length).min(1.0);
            if first > last {
                return None;
            }
            (first, last)
        };
        let z = d[spindle];
        return Some(Range::new(
            (a * z).min(b * z) + slab.low,
            (a * z).max(b * z) + slab.high,
        ));
    }
    let across = (0..3).find(|&i| i != spindle && i != ray)?;
    let t = times(p[spindle], d[spindle], slab)?;
    let y = p[across];
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for t_end in [t.low, t.high] {
        let gap = (d[across] * t_end - y).abs();
        if gap <= radius {
            let x = d[ray] * t_end;
            let half = ((radius - gap) * (radius + gap)).sqrt();
            low = low.min(x - half);
            high = high.max(x + half);
        }
    }
    if d[across] != 0.0 {
        let length = hypot(d[ray], d[across]);
        let nx = -radius * (d[across] / length);
        let ny = radius * (d[ray] / length);
        for (ox, oy) in [(nx, ny), (-nx, -ny)] {
            let f = (y - oy) / d[across];
            if f >= t.low && f <= t.high {
                let x = d[ray].mul_add(f, ox);
                low = low.min(x);
                high = high.max(x);
            }
        }
    }
    (low <= high).then_some(Range::new(low, high))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stock::{Settings, StockShape, planning::sweep};
    use std::collections::BTreeMap;

    fn solid() -> PlanningStock {
        let shape = StockShape::Box {
            min: [0.0; 3],
            max: [10.0, 10.0, 10.0],
        };
        let settings = Settings {
            spacing: Some(0.25),
            ..Settings::default()
        };
        sweep(&[], shape, &BTreeMap::new(), settings, None)
            .unwrap()
            .stock
    }

    fn standing_at(radius_mm: f64) -> FlatCutterSweep {
        // A cell corner, as far from every centre line as a point can be.
        let tip = [5.0, 5.0, 5.0];
        FlatCutterSweep {
            from: tip,
            to: tip,
            axis: [0.0, 0.0, 1.0],
            radius_mm,
            flute_mm: 2.0,
            tolerance_mm: 0.02,
        }
    }

    #[test]
    fn a_cutter_thinner_than_the_ray_spacing_is_never_proved_clear() {
        let stock = solid();
        assert!(stock.contains([5.0, 5.0, 5.5], f64::INFINITY));
        for radius in [0.05, 0.115, 0.19] {
            let audit = stock.audit_flat_cutter(standing_at(radius));
            assert!(
                matches!(audit.verdict, CutterColumnVerdict::Unresolved),
                "radius {radius}: {:?}",
                audit.verdict
            );
        }
        let audit = stock.audit_flat_cutter(standing_at(0.5));
        assert!(matches!(audit.verdict, CutterColumnVerdict::Contact { .. }));
    }

    /// The columns are tested in parallel; the answer is the one pass's,
    /// whatever the thread count: the same witness and the same count of
    /// columns tested before it.
    #[test]
    fn a_cutter_audit_does_not_depend_on_the_thread_count() {
        let stock = tilted_cut([0.0, 0.0, 1.0], [8.0, 10.0, 14.0]);
        let moves = [
            ([8.0, 10.0, 14.0], [12.0, 10.0, 14.0]),
            ([12.0, 10.0, 14.0], [15.0, 10.0, 14.0]),
            ([8.0, 10.0, 14.0], [8.0, 13.0, 14.0]),
            ([8.0, 10.0, 22.0], [8.0, 10.0, 13.5]),
        ];
        let audit = |threads: usize| {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| {
                moves
                    .map(|(from, to)| {
                        let audit = stock.audit_flat_cutter(FlatCutterSweep {
                            from,
                            to,
                            axis: [0.0, 0.0, 1.0],
                            radius_mm: 1.5,
                            flute_mm: 10.0,
                            tolerance_mm: 0.01,
                        });
                        format!("{} {:?}", audit.columns_tested, audit.verdict)
                    })
                    .to_vec()
            })
        };
        let one = audit(1);
        assert_eq!(audit(7), one);
        assert!(one[0].contains("Clear"), "{one:?}");
        assert!(
            one[1].contains("Contact") && one[2].contains("Contact"),
            "{one:?}"
        );
    }

    /// A floor faced in the lower half of a ray cell. The rays across that
    /// cell pass above the floor, where the face removed the stock, so the
    /// stock model holds the sliver of the cell under the floor as air, and
    /// the cutter's audit does too. One cell down it is stock to both.
    #[test]
    fn a_cutter_audit_counts_stock_as_the_stock_model_does() {
        let shape = StockShape::Box {
            min: [0.0; 3],
            max: [10.0, 10.0, 10.0],
        };
        let settings = Settings {
            spacing: Some(0.25),
            ..Settings::default()
        };
        // Cells along Z run from 5.0 to 5.25 with their centre at 5.125.
        let floor = 5.05;
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0.0, 8.0],
                radius: SlabRadius::Linear {
                    low: 3.0,
                    high: 3.0,
                },
                component: Component::Cutter,
            }],
        )]);
        let pose = |x: f64, y: f64| chipwise_geom::array::Pose {
            tip: [x, y, floor],
            axis: [0.0, 0.0, 1.0],
        };
        let rows: Vec<_> = (0..6)
            .flat_map(|row| {
                let y = 2.0 + 1.5 * row as f64;
                [(pose(-4.0, y), pose(14.0, y))]
            })
            .enumerate()
            .map(|(i, (from, to))| crate::stock::PoseMove {
                from,
                to,
                rapid: false,
                tool: Some(1),
                op: Some(0),
                line: i,
                t0: i as f64,
                t1: i as f64 + 1.0,
            })
            .collect();
        let stock = sweep(&rows, shape, &slabs, settings, None).unwrap().stock;
        let travel = |z: f64| {
            stock
                .audit_flat_cutter(FlatCutterSweep {
                    from: [3.0, 5.0, z],
                    to: [7.0, 5.0, z],
                    axis: [0.0, 0.0, 1.0],
                    radius_mm: 1.0,
                    flute_mm: 2.0,
                    tolerance_mm: 0.001,
                })
                .verdict
        };
        // 0.03 mm under the floor: stock on the Z rays, air to the model.
        assert!(
            !stock
                .stock
                .contains([5.0, 5.0, floor - 0.02], f64::INFINITY)
        );
        assert!(
            matches!(travel(floor - 0.03), CutterColumnVerdict::Clear),
            "{:?}",
            travel(floor - 0.03)
        );
        // Into the cell below, whose centre is under the floor.
        let below = 4.8;
        assert!(stock.stock.contains([5.0, 5.0, below], f64::INFINITY));
        let CutterColumnVerdict::Contact { point, .. } = travel(below) else {
            panic!("{:?}", travel(below));
        };
        assert!(stock.stock.contains(point, f64::INFINITY), "{point:?}");
    }

    /// A 20 mm cube with a 3 mm cutter plunged along an axis tilted 30
    /// degrees from Z, to a tip at `bottom`, then fed 4 mm along X.
    fn tilted_cut(axis: Point, bottom: Point) -> PlanningStock {
        let shape = StockShape::Box {
            min: [0.0; 3],
            max: [20.0; 3],
        };
        let settings = Settings {
            spacing: Some(0.25),
            ..Settings::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0.0, 10.0],
                radius: SlabRadius::Linear {
                    low: 1.5,
                    high: 1.5,
                },
                component: Component::Cutter,
            }],
        )]);
        let pose = |tip| chipwise_geom::array::Pose { tip, axis };
        let above = std::array::from_fn(|i| bottom[i] + 8.0 * axis[i]);
        let along = [bottom[0] + 4.0, bottom[1], bottom[2]];
        let moves: Vec<_> = [(above, bottom), (bottom, along)]
            .into_iter()
            .enumerate()
            .map(|(i, (from, to))| crate::stock::PoseMove {
                from: pose(from),
                to: pose(to),
                rapid: false,
                tool: Some(1),
                op: Some(0),
                line: i,
                t0: i as f64,
                t1: i as f64 + 1.0,
            })
            .collect();
        sweep(&moves, shape, &slabs, settings, None).unwrap().stock
    }

    #[test]
    fn a_tilted_cutter_is_proved_clear_where_it_cut_and_meets_the_stock_beside_it() {
        let (sin, cos) = chipwise_trig::sin_cos(30f64.to_radians());
        let axis = [0.0, -sin, cos];
        let bottom = [8.0, 10.0, 14.0];
        let stock = tilted_cut(axis, bottom);
        let above = std::array::from_fn(|i| bottom[i] + 8.0 * axis[i]);
        let along = [bottom[0] + 4.0, bottom[1], bottom[2]];
        let audit = |from, to, radius_mm| {
            stock
                .audit_flat_cutter(FlatCutterSweep {
                    from,
                    to,
                    axis,
                    radius_mm,
                    flute_mm: 10.0,
                    tolerance_mm: 1e-6,
                })
                .verdict
        };
        let clear = |verdict| matches!(verdict, CutterColumnVerdict::Clear);
        let contact = |verdict| matches!(verdict, CutterColumnVerdict::Contact { .. });
        // Out of the column it cut, back in, and along the slot it cut.
        assert!(
            clear(audit(bottom, above, 1.5)),
            "{:?}",
            audit(bottom, above, 1.5)
        );
        assert!(clear(audit(above, bottom, 1.5)));
        assert!(clear(audit(bottom, along, 1.5)));
        assert!(clear(audit(along, bottom, 1.5)));
        // Beyond the slot, and a wider cutter in the column, meet stock.
        let further = [bottom[0] + 7.0, bottom[1], bottom[2]];
        assert!(contact(audit(along, further, 1.5)));
        assert!(contact(audit(bottom, above, 1.6)));
        // Lower than the cut, the end of the cutter is in stock.
        let deeper = std::array::from_fn(|i| bottom[i] - 0.3 * axis[i]);
        assert!(contact(audit(above, deeper, 1.5)));
        // The depth is tightened past the tolerance, and stays a lower bound.
        for (verdict, most) in [
            (audit(bottom, above, 1.6), 0.1),
            (audit(above, deeper, 1.5), 0.3),
        ] {
            let CutterColumnVerdict::Contact { depth_mm, .. } = verdict else {
                panic!("{verdict:?}");
            };
            assert!(
                depth_mm > 1e-3 && depth_mm <= most + 1e-6,
                "{depth_mm} of {most}"
            );
        }
    }
}
