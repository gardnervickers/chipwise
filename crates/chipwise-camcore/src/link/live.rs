//! Height of the live stock under a tool footprint.
//!
//! A height read here only proposes where an entry, approach or withdrawal
//! may change from rapid to feed. The stock and scene sweeps still certify
//! every move, so a height field that misses a thin feature costs a
//! fallback rather than a collision.

use std::sync::{Arc, Mutex};

use chipwise_geom::{Aabb2, Aabb3, Point2, Point3, Rigid, Unit3, UnitIn, Vec3};
use chipwise_kinematics::Transform;
use chipwise_stockview::{Grid2, PlaneFrame, Region, StockView};

use super::stock::corners;

/// Coarsest and finest sample spacing asked of a height field, in mm.
const PITCH_MM: std::ops::RangeInclusive<f64> = 0.05..=0.5;
/// Largest height field, in cells. A larger stock is sampled more coarsely.
const MAX_CELLS: f64 = 400_000.0;

/// One height field grid over the whole scope along one axis. The stock is
/// asked for the top under each footprint on it, so a cut elsewhere leaves
/// every answer it gave as it was.
struct Layer<'a> {
    stock: &'a dyn StockView,
    /// The frame's origin, which heights are measured from.
    zero: Point3,
    u: Unit3,
    v: Unit3,
    frame: PlaneFrame,
    grid: Grid2,
}

/// The work frame seen from the part: its axes and its zero.
///
/// Samples are placed on a lattice fixed to the work frame, so the same
/// tool footprint on the same stock reads the same samples however the
/// part's own coordinates are placed on the machine.
#[derive(Clone, Copy)]
struct Work {
    axes: [Vec3; 3],
    zero: Point3,
}

impl Work {
    /// The part frame itself, when the setup is unknown or not rigid.
    const PART: Self = Self {
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        zero: Point3::ZERO,
    };

    /// From a row-major `work_from_part` transform.
    fn from_setup(work_from_part: Option<&Transform>) -> Self {
        let Some(frame) = work_from_part
            .copied()
            .and_then(|m| chipwise_kinematics::WorkFrame::new(m).ok())
        else {
            return Self::PART;
        };
        Self {
            axes: Vec3::AXES.map(|a| Vec3::from_array(frame.part_vector(a.to_array()))),
            zero: Point3::from_array(frame.part_point([0.; 3])),
        }
    }

    /// The chart axes for heights along `axis`: work X, or work Y for an
    /// axis near X, made square to `axis`.
    fn chart_axes(self, axis: Unit3) -> Option<(Unit3, Unit3)> {
        let axis = axis.get();
        let [x, y, _] = self.axes;
        let reference = if x.dot(axis).abs() <= 0.9 { x } else { y };
        let u = Unit3::new(reference - axis * reference.dot(axis))?;
        let v = Unit3::new(axis.cross(u.get()))?;
        Some((u, v))
    }
}

/// Height fields of one stock snapshot along the tool axes that ask for one.
pub(super) struct LiveStock<'a> {
    /// The actual snapshot behind the height proposals for this batch.
    pub(super) stock: &'a dyn StockView,
    scope: Aabb3,
    pitch: f64,
    work: Work,
    layers: Mutex<Vec<(Unit3, Option<Arc<Layer<'a>>>)>>,
}

impl<'a> LiveStock<'a> {
    /// `scope` must enclose all material of `stock`. Samples are spaced a
    /// quarter of the cutter radius apart where the stock is small enough,
    /// on a lattice fixed to the setup's work frame, or to the part frame
    /// without one.
    pub(super) fn new(
        stock: &'a dyn StockView,
        scope: Aabb3,
        cutter_radius: f64,
        work_from_part: Option<&Transform>,
    ) -> Self {
        Self {
            stock,
            scope,
            pitch: (cutter_radius / 4.0).clamp(*PITCH_MM.start(), *PITCH_MM.end()),
            work: Work::from_setup(work_from_part),
            layers: Mutex::new(Vec::new()),
        }
    }

    fn layer(&self, axis: Unit3) -> Option<Arc<Layer<'a>>> {
        let mut layers = self.layers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, layer)) = layers.iter().find(|(known, _)| *known == axis) {
            return layer.clone();
        }
        // A simultaneous path would ask for a field per pose.
        if layers.len() >= 8 {
            return None;
        }
        let layer = self.build(axis).map(Arc::new);
        layers.push((axis, layer.clone()));
        layer
    }

    fn build(&self, axis: Unit3) -> Option<Layer<'a>> {
        let zero = self.work.zero;
        let (u, v) = self.work.chart_axes(axis)?;
        let frame: PlaneFrame = Rigid::from_axes(zero, u, v, 1e-9).ok()?;
        // Heights are measured from the frame plane through the work zero,
        // along its normal.
        if frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner().get().dot(axis.get()) < 1.0 - 1e-9 {
            return None;
        }
        let mut lo = Point2::splat(f64::INFINITY);
        let mut hi = Point2::splat(f64::NEG_INFINITY);
        for corner in corners(self.scope) {
            let p = Point2::new((corner - zero).dot(u.get()), (corner - zero).dot(v.get()));
            lo = lo.min(p);
            hi = hi.max(p);
        }
        // Count whole cells, including the padding and both boundary
        // cells. A slender diagonal part can have a very large box. When
        // its box would force coarser samples, ask for the actual extents
        // in the sampling plane before reducing the resolution.
        let lattice = |lo: Point2, hi: Point2, pitch: f64| {
            let first = ((lo - Point2::splat(self.pitch)) / pitch).floor();
            let last = ((hi + Point2::splat(self.pitch)) / pitch).ceil();
            let count = last - first;
            let domain = Aabb2 {
                min: first * pitch,
                max: last * pitch,
            };
            (domain, count)
        };
        let mut pitch = self.pitch;
        let (_, size) = lattice(lo, hi, pitch);
        if size.x * size.y > MAX_CELLS {
            let [x, y] = [Unit3::X, Unit3::Y].map(|direction| {
                self.stock
                    .material_extent_in(&frame, direction)
                    .ok()
                    .flatten()
            });
            if let (Some([x0, x1]), Some([y0, y1])) = (x, y) {
                lo = Point2::new(x0, y0);
                hi = Point2::new(x1, y1);
            }
        }
        let grid = loop {
            let (domain, count) = lattice(lo, hi, pitch);
            if !count.is_finite() || !pitch.is_finite() {
                return None;
            }
            if count.x * count.y <= MAX_CELLS {
                break Grid2::new(domain, [count.x as usize, count.y as usize]).ok()?;
            }
            pitch *= 2.0;
        };
        Some(Layer {
            stock: self.stock,
            zero,
            u,
            v,
            frame,
            grid,
        })
    }

    /// Height above `tip`, along `axis`, of the highest stock within `radius`
    /// of the axis line through `tip`. Negative when all of that stock is
    /// below the tip, and negative infinity when there is none. `None` when
    /// this stock has no height field along `axis`.
    pub(super) fn top_over_disc(&self, tip: Point3, axis: Unit3, radius: f64) -> Option<f64> {
        let layer = self.layer(axis)?;
        Some(layer.top(layer.chart(tip), radius)? - layer.level(tip, axis))
    }

    /// The strict threshold version of [Self::top_over_disc]. A missing
    /// field cannot establish that the tip is high enough.
    pub(super) fn below_disc(&self, tip: Point3, axis: Unit3, radius: f64, limit: f64) -> bool {
        self.layer(axis).is_some_and(|layer| {
            layer
                .stock
                .top_below(
                    &layer.frame,
                    layer.grid,
                    layer.chart(tip),
                    radius + layer.grid.pitch().length(),
                    layer.level(tip, axis),
                    limit,
                )
                .unwrap_or(false)
        })
    }

    /// As [Self::top_over_disc], but only over samples wholly inside the
    /// disc, so stock just outside its edge does not count.
    pub(super) fn top_inside_disc(&self, tip: Point3, axis: Unit3, radius: f64) -> Option<f64> {
        let layer = self.layer(axis)?;
        let inset = 2.0 * layer.grid.pitch().length();
        if radius <= inset {
            return None;
        }
        Some(layer.top(layer.chart(tip), radius - inset)? - layer.level(tip, axis))
    }

    /// Whether the stock proves a cylinder along one of its own axes empty.
    /// False leaves it unresolved.
    pub(super) fn excludes_axial_cylinder(&self, start: Point3, end: Point3, radius: f64) -> bool {
        let cylinder = Region::Cylinder { start, end, radius };
        self.stock.proves_clear(&cylinder, 0.0)
    }

    /// As [Self::top_over_disc] for a disc moved from `from` to `to`,
    /// measured above `from`.
    pub(super) fn top_over_run(
        &self,
        from: Point3,
        to: Point3,
        axis: Unit3,
        radius: f64,
    ) -> Option<f64> {
        let layer = self.layer(axis)?;
        let (a, b) = (layer.chart(from), layer.chart(to));
        let pitch = layer.grid.pitch().min_element();
        let steps = (a.distance(b) / radius.max(pitch)).ceil().max(1.0) as usize;
        // Discs a radius apart leave gaps at the sides. Widen them to cover
        // the whole stadium.
        let reach = radius * 1.16 + layer.grid.pitch().length();
        let top = layer
            .stock
            .top_along(&layer.frame, layer.grid, a, b, steps, reach)
            .ok()?
            .unwrap_or(f64::NEG_INFINITY);
        Some(top - layer.level(from, axis))
    }
}

impl Layer<'_> {
    fn chart(&self, point: Point3) -> Point2 {
        let point = point - self.zero;
        Point2::new(point.dot(self.u.get()), point.dot(self.v.get()))
    }

    /// Height of `point` along `axis` above the frame plane.
    fn level(&self, point: Point3, axis: Unit3) -> f64 {
        (point - self.zero).dot(axis.get())
    }

    /// Highest sample within `radius` of a chart point, as a coordinate
    /// along the axis, and negative infinity when there is none. Samples
    /// sit at cell centres, so the disc grows by a cell diagonal. `None`
    /// when the stock cannot give heights there.
    fn top(&self, center: Point2, radius: f64) -> Option<f64> {
        let reach = radius + self.grid.pitch().length();
        let top = self
            .stock
            .top_within(&self.frame, self.grid, center, reach)
            .ok()?;
        Some(top.unwrap_or(f64::NEG_INFINITY))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
    use chipwise_geom::{
        Curve3,
        glam::{DAffine3, DMat4, DQuat},
    };
    use chipwise_stockview::{
        AnalyticStock, CommitOptions, DexelSettings, DexelStock, HeightField, StockBlank, ToolTable,
    };
    use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};

    /// A block with a stepped slot cut across it, so heights differ from
    /// cell to cell.
    fn stepped() -> (Arc<dyn StockView>, Aabb3) {
        let bounds = Aabb3 {
            min: Point3::new(-3.7, 1.3, -10.0),
            max: Point3::new(36.3, 31.3, 0.0),
        };
        let blank = DexelStock::new(
            StockBlank::Box(bounds),
            DexelSettings {
                spacing: Some(0.25),
                finish_tolerance: 0.01,
            },
        )
        .unwrap();
        let tool = ToolId("flat".into());
        let mut tools = ToolTable::new();
        tools.insert(
            tool.clone(),
            Assembly::new(
                Cutter::new(CutterShape::Flat { diameter: 4.0 }, 12.0).unwrap(),
                AssemblyGeometry {
                    stickout: 14.0,
                    shank_diameter: 4.0,
                    neck: None,
                    gauge_length: None,
                    spindle_nose: None,
                },
                None,
            )
            .unwrap(),
        );
        let nodes: Vec<_> = (0..=8)
            .map(|i| {
                let t = f64::from(i);
                Point3::new(-6.0 + 5.5 * t, 6.0 + 2.9 * t, -0.6 * t - 0.3)
            })
            .collect();
        let path = Toolpath {
            op: OpId("steps".into()),
            tool,
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: nodes
                    .windows(2)
                    .map(|ends| Move {
                        curve: Curve3::line(ends[0], ends[1]).unwrap(),
                        kind: MoveKind::Cut,
                        feed: Feed::PerMinute(600.0),
                        tag: Default::default(),
                    })
                    .collect(),
            }],
            tolerance: Default::default(),
        };
        let cut = blank
            .commit(&path, &tools, CommitOptions::default())
            .unwrap();
        (Arc::new(cut), bounds)
    }

    /// The top over a disc as read from one field over the whole grid.
    fn whole_top(grid: Grid2, field: &HeightField, center: Point2, radius: f64) -> f64 {
        let [nx, ny] = grid.dimensions();
        let reach = radius + grid.pitch().length();
        let mut top = f64::NEG_INFINITY;
        for row in 0..ny {
            for column in 0..nx {
                let at = grid.center(column, row).unwrap();
                if at.distance_squared(center) <= reach * reach
                    && let Some(height) = field.heights_mm[column + nx * row]
                {
                    top = top.max(height);
                }
            }
        }
        top
    }

    #[test]
    fn a_footprint_top_is_the_top_of_the_whole_field_under_it() {
        let (stock, scope) = stepped();
        let live = LiveStock::new(stock.as_ref(), scope, 0.8, None);
        let layer = live.layer(Unit3::Z).unwrap();
        let [nx, ny] = layer.grid.dimensions();
        // Larger than a tile of the stock's cache, and not a whole number of them.
        assert!(nx > 96 && ny > 96, "{nx} x {ny}");
        assert!(nx % 32 != 0 || ny % 32 != 0, "{nx} x {ny}");

        let whole = stock.heightfield(&layer.frame, layer.grid).unwrap();
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut seen = std::collections::BTreeSet::new();
        for sample in 0..800 {
            let center = layer.chart(Point3::new(
                -8.0 + 50.0 * random(),
                -3.0 + 40.0 * random(),
                0.0,
            ));
            // Small discs fit inside the slot; large ones span tiles.
            let radius = 0.05 + if sample % 2 == 0 { 1.2 } else { 6.0 } * random();
            let tiled = layer.top(center, radius).unwrap();
            let expected = whole_top(layer.grid, &whole, center, radius);
            assert_eq!(tiled.to_bits(), expected.to_bits(), "{center:?} {radius}");
            seen.insert(tiled.to_bits());
        }
        // Depths along the slot, the uncut top and no stock at all are
        // among the answers.
        assert!(seen.len() > 6, "{} distinct tops", seen.len());
    }

    #[test]
    fn a_run_keeps_the_individual_disc_sampling_rule() {
        let (stock, scope) = stepped();
        let live = LiveStock::new(stock.as_ref(), scope, 0.8, None);
        let layer = live.layer(Unit3::Z).unwrap();
        let whole = stock.heightfield(&layer.frame, layer.grid).unwrap();
        let radius: f64 = 0.6;
        for (from, to) in [
            (Point3::new(-6., 6., -4.), Point3::new(38., 29.2, -4.)),
            (Point3::new(5., 11.8, 1.), Point3::new(7., 12.8, 1.)),
            (Point3::new(-20., 6., 3.), Point3::new(-20., 6., 3.)),
        ] {
            let disc = whole_top(layer.grid, &whole, layer.chart(from), radius) - from.z;
            for limit in [disc, disc + 0.1, 0.] {
                assert_eq!(live.below_disc(from, Unit3::Z, radius, limit), disc < limit);
            }
            let (a, b) = (layer.chart(from), layer.chart(to));
            let n = (a.distance(b) / radius.max(layer.grid.pitch().min_element()))
                .ceil()
                .max(1.) as usize;
            let expected = (0..=n)
                .map(|i| {
                    whole_top(
                        layer.grid,
                        &whole,
                        a.lerp(b, i as f64 / n as f64),
                        radius * 1.16,
                    )
                })
                .fold(f64::NEG_INFINITY, f64::max)
                - from.z;
            let actual = live.top_over_run(from, to, Unit3::Z, radius).unwrap();
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
    }

    /// Where the part is modelled relative to the work frame.
    #[derive(Clone, Copy)]
    struct Placement {
        part_from_work: DAffine3,
        setup: Option<Transform>,
    }

    impl Placement {
        /// The part modelled in work coordinates, with no setup.
        fn unset() -> Self {
            Self {
                part_from_work: DAffine3::IDENTITY,
                setup: None,
            }
        }

        /// The part modelled turned by `rotation` and moved by `shift`, and
        /// a setup that puts it back.
        fn compensated(rotation: DQuat, shift: Vec3) -> Self {
            let part_from_work = DAffine3::from_rotation_translation(rotation, shift);
            let work_from_part = DMat4::from(part_from_work.inverse()).transpose();
            Self {
                part_from_work,
                setup: Some(work_from_part.to_cols_array()),
            }
        }

        /// The same model without the setup that says where it is.
        fn forgotten(self) -> Self {
            Self {
                setup: None,
                ..self
            }
        }

        fn point(&self, point: Point3) -> Point3 {
            self.part_from_work.transform_point3(point)
        }

        fn axis(&self, axis: Unit3) -> Unit3 {
            Unit3::new(self.part_from_work.transform_vector3(axis.get())).unwrap()
        }

        fn blank(&self, blank: StockBlank) -> StockBlank {
            match blank {
                StockBlank::Box(bounds) => {
                    StockBlank::Box(Aabb3::from_points(corners(bounds).map(|c| self.point(c))))
                }
                StockBlank::Cylinder { start, end, radius } => StockBlank::Cylinder {
                    start: self.point(start),
                    end: self.point(end),
                    radius,
                },
            }
        }
    }

    /// The clocked and the oblique, translated placements.
    fn turned() -> [Placement; 2] {
        [
            Placement::compensated(
                DQuat::from_rotation_z(37.1_f64.to_radians()),
                Vec3::new(12.3, -7.9, 4.4),
            ),
            Placement::compensated(
                DQuat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7),
                Vec3::new(-41.7, 18.2, -9.6),
            ),
        ]
    }

    /// A footprint in work coordinates, and the run it makes.
    #[derive(Clone, Copy)]
    struct Footprint {
        tip: Point3,
        axis: Unit3,
        radius: f64,
        run: Vec3,
    }

    /// Below-disc limits asked of every footprint, in mm above its tip.
    const LIMITS: [f64; 3] = [-1.3, 0.7, 4.1];

    /// Each footprint's top over its disc, inside its disc and over its
    /// run, read from an exact `blank` modelled at `place`.
    fn answers(blank: StockBlank, place: Placement, footprints: &[Footprint]) -> Vec<[f64; 3]> {
        let stock = AnalyticStock::new(place.blank(blank), 0.01).unwrap();
        let scope = stock.material_bounds().unwrap();
        let live = LiveStock::new(&stock, scope, 1.6, place.setup.as_ref());
        footprints
            .iter()
            .map(|f| {
                let (tip, axis) = (place.point(f.tip), place.axis(f.axis));
                let disc = live.top_over_disc(tip, axis, f.radius).unwrap();
                for limit in LIMITS {
                    assert_eq!(live.below_disc(tip, axis, f.radius, limit), disc < limit);
                }
                [
                    disc,
                    live.top_inside_disc(tip, axis, f.radius).unwrap(),
                    live.top_over_run(tip, place.point(f.tip + f.run), axis, f.radius)
                        .unwrap(),
                ]
            })
            .collect()
    }

    /// The largest difference between two sets of answers. Answers that
    /// disagree on whether there is stock at all differ infinitely.
    fn largest_difference(a: &[[f64; 3]], b: &[[f64; 3]]) -> f64 {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .map(|(a, b)| if a == b { 0.0 } else { (a - b).abs() })
            .fold(0.0, f64::max)
    }

    fn sweep(axes: &[Vec3], tips: &[Point3], radii: &[f64], run: Vec3) -> Vec<Footprint> {
        let mut footprints = Vec::new();
        for &axis in axes {
            let axis = Unit3::new(axis).unwrap();
            for &tip in tips {
                for &radius in radii {
                    footprints.push(Footprint {
                        tip,
                        axis,
                        radius,
                        run,
                    });
                }
            }
        }
        footprints
    }

    #[test]
    fn a_compensated_part_frame_reads_the_same_heights_of_a_bar() {
        // A bar along work X. Tool axes square to it, oblique, and near
        // its own axis (where the chart turns to work Y).
        let bar = StockBlank::Cylinder {
            start: Point3::new(-25.0, 0.0, 0.0),
            end: Point3::new(25.0, 0.0, 0.0),
            radius: 15.0,
        };
        let axes = [
            Vec3::Z,
            Vec3::new(0.3, -0.4, 0.866),
            Vec3::new(0.95, 0.1, 0.3),
        ];
        let mut tips = Vec::new();
        for x in [-21.3, -3.1, 7.7, 24.6] {
            for y in [-16.2, -9.4, 0.13, 6.8, 14.1] {
                for z in [17.5, 4.2] {
                    tips.push(Point3::new(x, y, z));
                }
            }
        }
        let footprints = sweep(&axes, &tips, &[1.5, 3.7], Vec3::new(-2.1, 6.4, 1.7));
        let reference = answers(bar, Placement::unset(), &footprints);
        let distinct: std::collections::BTreeSet<_> =
            reference.iter().flatten().map(|a| a.to_bits()).collect();
        assert!(distinct.len() > 40, "{} distinct answers", distinct.len());
        assert!(reference.iter().flatten().any(|a| a.is_finite()));

        let identity = Placement::compensated(DQuat::IDENTITY, Vec3::ZERO);
        assert_eq!(answers(bar, identity, &footprints), reference);
        for place in turned() {
            let moved = answers(bar, place, &footprints);
            let difference = largest_difference(&reference, &moved);
            assert!(difference <= 1e-9, "{difference}");
            // The sampler alone: the part's own lattice reads other samples.
            let unplaced = answers(bar, place.forgotten(), &footprints);
            let difference = largest_difference(&reference, &unplaced);
            assert!(difference > 1e-5, "{difference}");
        }
    }

    #[test]
    fn a_compensated_part_frame_finds_the_same_block_edges() {
        // Footprints stepping across two edges of a block: a sample just
        // inside or outside the edge decides whether there is stock.
        let block = StockBlank::Box(Aabb3 {
            min: Point3::new(-10.3, -6.1, -8.0),
            max: Point3::new(12.9, 7.7, 0.0),
        });
        let mut tips = Vec::new();
        for k in -40..=40 {
            let step = 0.037 * f64::from(k);
            tips.push(Point3::new(12.9 + step, 0.3, 5.0));
            tips.push(Point3::new(1.1, 7.7 + step, 5.0));
        }
        let footprints = sweep(
            &[Vec3::Z, Vec3::new(0.2, 0.1, 0.97)],
            &tips,
            &[1.5],
            Vec3::new(-3.1, 0.8, 0.0),
        );
        let reference = answers(block, Placement::unset(), &footprints);
        let flat = reference.iter().flatten();
        assert!(flat.clone().any(|a| *a == f64::NEG_INFINITY));
        assert!(flat.clone().any(|a| a.is_finite()));
        for place in [
            Placement::compensated(
                DQuat::from_rotation_z(-std::f64::consts::FRAC_PI_2),
                Vec3::new(31.17, -4.43, 2.9),
            ),
            Placement::compensated(
                DQuat::from_rotation_y(std::f64::consts::PI),
                Vec3::new(-5.81, 0.66, 12.05),
            ),
        ] {
            let moved = answers(block, place, &footprints);
            let difference = largest_difference(&reference, &moved);
            assert!(difference <= 1e-9, "{difference}");
            let unplaced = answers(block, place.forgotten(), &footprints);
            assert!(largest_difference(&reference, &unplaced) > 1e-5);
        }
    }

    #[test]
    fn a_crest_reads_the_sample_half_a_pitch_off_the_work_zero() {
        // Samples sit at odd multiples of half the pitch from the work zero,
        // so under a level footprint the highest sample of a bar along work
        // X stands sqrt(r² - (pitch / 2)²) above the bar's axis, wherever
        // the part is modelled. Turning the bar down moves it with r.
        let pitch: f64 = 1.6 / 4.0;
        for radius in [15.0, 14.6] {
            let bar = StockBlank::Cylinder {
                start: Point3::new(-25.0, 0.0, 0.0),
                end: Point3::new(25.0, 0.0, 0.0),
                radius,
            };
            let tips = [-12.3, 0.0, 9.9].map(|x| Point3::new(x, 0.0, 30.0));
            let footprints = sweep(&[Vec3::Z], &tips, &[2.0], Vec3::new(17.0, 0.0, 0.0));
            let expected = (radius * radius - pitch * pitch / 4.0).sqrt() - 30.0;
            let [clocked, oblique] = turned();
            for place in [Placement::unset(), clocked, oblique] {
                for answer in answers(bar, place, &footprints).iter().flatten() {
                    assert!((answer - expected).abs() <= 1e-9, "{answer} {expected}");
                }
            }
        }
    }

    #[test]
    fn a_setup_that_is_not_rigid_leaves_the_part_frame() {
        let mut scaled = chipwise_kinematics::IDENTITY;
        scaled[0] = 2.0;
        let mut mirrored = chipwise_kinematics::IDENTITY;
        mirrored[10] = -1.0;
        let mut broken = chipwise_kinematics::IDENTITY;
        broken[3] = f64::NAN;
        for setup in [scaled, mirrored, broken] {
            let work = Work::from_setup(Some(&setup));
            assert_eq!(work.axes, Work::PART.axes);
            assert_eq!(work.zero, Work::PART.zero);
        }
    }

    /// A long narrow cylinder fills few cells in the work plane. Its
    /// oblique part box alone would force the sampler onto a coarser grid.
    #[test]
    fn a_slender_blank_keeps_its_resolution_in_an_oblique_part_frame() {
        let blank = StockBlank::Cylinder {
            start: Point3::new(-700., 0., 0.),
            end: Point3::new(700., 0., 0.),
            radius: 4.,
        };
        for placement in [
            Placement::unset(),
            Placement::compensated(DQuat::from_rotation_z(0.74), Vec3::new(-3.1, 12.6, -25.7)),
        ] {
            let stock = AnalyticStock::new(placement.blank(blank), 0.01).unwrap();
            let live = LiveStock::new(
                &stock,
                stock.material_bounds().unwrap(),
                1.6,
                placement.setup.as_ref(),
            );
            let layer = live.layer(placement.axis(Unit3::Z)).unwrap();
            for step in layer.grid.pitch().to_array() {
                assert!((step - 0.4).abs() < 1e-10, "unexpected pitch {step}");
            }
            let [nx, ny] = layer.grid.dimensions();
            assert!((nx * ny) as f64 <= MAX_CELLS);
        }
    }

    #[test]
    fn a_large_stock_keeps_the_cell_budget_on_a_doubled_pitch() {
        let bounds = Aabb3 {
            min: Point3::new(-1000.0, -500.0, -50.0),
            max: Point3::new(1000.0, 500.0, 0.0),
        };
        let stock = AnalyticStock::new(StockBlank::Box(bounds), 0.01).unwrap();
        for setup in [None, turned()[1].setup] {
            let live = LiveStock::new(&stock, bounds, 1.6, setup.as_ref());
            let layer = live.layer(Unit3::Z).unwrap();
            let [nx, ny] = layer.grid.dimensions();
            assert!((nx * ny) as f64 <= MAX_CELLS, "{nx} x {ny}");
            let ratio = layer.grid.pitch().x / 0.4;
            assert!((ratio - ratio.round()).abs() < 1e-9, "{ratio}");
            assert!(
                ratio >= 2.0 && (ratio.round() as u32).is_power_of_two(),
                "{ratio}"
            );
        }
    }
}
