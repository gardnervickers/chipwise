//! Point queries on the recorded sweep history. Dexel witnesses describe
//! the original blank, but their removal times belong to nearby points.
//! A thin floor or a grazing recut can be on the other side of that cut.
use super::{Material, SweptStock};
use chipwise_geom::array::Point;

mod row;

// Keep neighbouring sweeps together. A leaf visits at most this many
// records, even for a toolpath containing millions of small chords.
const LEAF_SIZE: usize = 8;

#[derive(Clone, Copy)]
struct Bounds {
    min: Point,
    max: Point,
    start: f64,
}

impl Bounds {
    const EMPTY: Self = Self {
        min: [f64::INFINITY; 3],
        max: [f64::NEG_INFINITY; 3],
        start: f64::INFINITY,
    };

    fn include(&mut self, other: Self) {
        self.start = self.start.min(other.start);
        for i in 0..3 {
            self.min[i] = self.min[i].min(other.min[i]);
            self.max[i] = self.max[i].max(other.max[i]);
        }
    }
}

fn inside(point: Point, min: Point, max: Point) -> bool {
    (0..3).all(|i| min[i] <= point[i] && point[i] <= max[i])
}

/// Immutable bound on one stock's recorded sweeps, reusable across poses
/// and threads. No sweep geometry or ray data is copied.
pub struct EngagementIndex<'a> {
    stock: &'a SweptStock,
    // Complete binary tree in replay order, root at 1. Adjacent chords
    // tend to be near one another in both time and space.
    nodes: Vec<Bounds>,
}

impl SweptStock {
    /// Build the point-query index in linear time. The only data it owns
    /// are bounds over consecutive groups of recorded sweeps.
    pub fn engagement_index(&self) -> EngagementIndex<'_> {
        let leaves = self.sweeps.len().div_ceil(LEAF_SIZE).next_power_of_two();
        let mut nodes = vec![Bounds::EMPTY; 2 * leaves];
        for (i, record) in self.sweeps.iter().enumerate() {
            nodes[leaves + i / LEAF_SIZE].include(Bounds {
                min: record.sweep.min,
                max: record.sweep.max,
                start: self.moves[record.motion].time_at(record.f0),
            });
        }
        for i in (1..leaves).rev() {
            let mut bounds = nodes[2 * i];
            bounds.include(nodes[2 * i + 1]);
            nodes[i] = bounds;
        }
        EngagementIndex { stock: self, nodes }
    }
}

impl<'a> EngagementIndex<'a> {
    /// The replay that supplied both the blank and its removal history.
    pub fn stock(&self) -> &'a SweptStock {
        self.stock
    }

    // Both Stock and Removed are votes for the original shell. The
    // winning removal source may miss this probe entirely.
    fn in_blank(&self, point: Point) -> bool {
        let grid = self.stock.grid;
        (0..3).all(|i| grid.min[i] <= point[i] && point[i] < grid.max[i])
            && !matches!(
                self.stock.material(point, grid.coord_index(point)),
                Material::Air
            )
    }

    /// Whether the initial shell contains the probe and no recorded sweep
    /// reached it strictly before this instant. Time is in replay seconds.
    /// A source line may occur more than once and own many distinct chords.
    pub fn contains_before_contact(&self, point: Point, time: f64, line: usize) -> bool {
        !time.is_nan() && self.in_blank(point) && !self.removed(1, point, time, line)
    }

    fn removed(&self, node: usize, point: Point, time: f64, line: usize) -> bool {
        let bounds = self.nodes[node];
        if bounds.start >= time || !inside(point, bounds.min, bounds.max) {
            return false;
        }
        let leaves = self.nodes.len() / 2;
        if node < leaves {
            return self.removed(2 * node, point, time, line)
                || self.removed(2 * node + 1, point, time, line);
        }
        let first = (node - leaves) * LEAF_SIZE;
        (first..(first + LEAF_SIZE).min(self.stock.sweeps.len())).any(|i| {
            let record = &self.stock.sweeps[i];
            if !inside(point, record.sweep.min, record.sweep.max) {
                return false;
            }
            let movement = &self.stock.moves[record.motion];
            if record.sweep.is_tilting() {
                if movement.time_at(record.f0) >= time {
                    return false;
                }
                // The same-line grace is capped at the span end. For a
                // span entirely before the playhead a witness suffices.
                if movement.time_at(record.f1) < time {
                    return record.sweep.reaches_point(point);
                }
            }
            let Some(fraction) = record.sweep.probe_contact(point) else {
                return false;
            };
            let mut progress = record.f0 + fraction * (record.f1 - record.f0);
            if movement.line == line {
                // Keep the leading surface through numerical tangency,
                // but never extend the grace past the end of this chord.
                progress = (progress + 1e-9).min(record.f1);
            }
            movement.time_at(progress) < time
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Material, inside};
    use crate::stock::{
        Grid, MachineMoves, MoveClock, MoveRecord, NEVER_CANCELED, PoseMove, ReplayInput, Settings,
        StockShape, StockSource, StockTransfer, SweepCompiler, SweepError, SweepSpan, SweptStock,
        sweep_input,
    };
    use crate::tool::Tool;
    use chipwise_cutter::CutterShape;
    use chipwise_geom::array::{IDENTITY, Pose, scale};
    use std::{
        collections::BTreeMap,
        sync::{Arc, atomic::AtomicBool},
    };

    const BOX: StockShape = StockShape::Box {
        min: [0.; 3],
        max: [8., 4., 4.],
    };

    fn cutter() -> Tool {
        Tool::from_shape(1, CutterShape::Flat { diameter: 2. }, 3., 4., 2., &[]).unwrap()
    }

    fn simulate(input: ReplayInput<'_>, shape: StockShape) -> SweptStock {
        sweep_input(
            input,
            StockSource::Shape(shape),
            Settings {
                spacing: Some(1.),
                ..Default::default()
            },
            &NEVER_CANCELED,
        )
        .unwrap()
        .0
    }

    fn pose(x: f64, y: f64, z: f64) -> Pose {
        Pose {
            tip: [x, y, z],
            axis: [0., 0., 1.],
        }
    }

    fn pass(from: Pose, to: Pose, start: f64) -> PoseMove {
        PoseMove {
            from,
            to,
            rapid: false,
            tool: Some(1),
            op: None,
            line: 7,
            t0: start,
            t1: start + 10.,
        }
    }

    // Neither the chronological tree nor the row masks participate in this
    // reference. Every probe searches the original sequence from the start.
    fn check_rows(stock: &SweptStock, dims: [usize; 3]) {
        let original = stock.grid;
        let grid = Grid::with_dims(original.min, original.max, dims).unwrap();
        let index = stock.engagement_index();
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                let row = index.sample_row(grid, y, z);
                assert_eq!(row.len(), dims[0]);
                for (x, actual) in row.into_iter().enumerate() {
                    let p = grid.point([x, y, z]);
                    if matches!(stock.material(p, original.coord_index(p)), Material::Air) {
                        assert!(matches!(actual, Material::Air));
                        continue;
                    }
                    let expected = stock.sweeps.iter().position(|record| {
                        let sweep = &record.sweep;
                        inside(p, sweep.min, sweep.max) && sweep.probe_contact(p).is_some()
                    });
                    match (expected, actual) {
                        (None, Material::Stock) => (),
                        (Some(first), Material::Removed { source, point }) => {
                            assert_eq!((first, p), (source as usize, point));
                        }
                        _ => panic!("Incorrect material at {p:?} on {dims:?}"),
                    }
                }
            }
        }
    }

    #[test]
    fn resampled_rows_keep_the_first_cut_across_mask_and_layer_boundaries() {
        let tilted = |tip| Pose {
            tip,
            axis: [0., 0.6, 0.8],
        };
        let ball =
            Tool::from_shape(2, CutterShape::Ball { diameter: 1.5 }, 3., 4., 1.5, &[]).unwrap();
        let mut moves: Vec<_> = (0..13)
            .map(|i| {
                let x = 0.5 + 0.56 * f64::from(i);
                let mut movement = pass(
                    tilted([x, 0., 1.]),
                    tilted([x + 0.3, 2.5, 2.]),
                    10. * f64::from(i),
                );
                if i % 2 == 1 {
                    movement.tool = Some(2);
                }
                movement
            })
            .collect();
        moves.push(pass(pose(-1., 2., 0.5), pose(9., 2., 0.5), 130.));
        let stock = simulate(
            ReplayInput::Poses(&moves, &BTreeMap::from([(1, cutter()), (2, ball)])),
            BOX,
        );
        for nx in [1, 63, 64, 65, 129] {
            check_rows(&stock, [nx, 11, 9]);
        }
    }

    #[test]
    fn remounted_rows_keep_prior_air_separate_from_new_cuts() {
        let tools = BTreeMap::from([(1, cutter())]);
        let slot = |z| pass(pose(-1., 2., z), pose(9., 2., z), 0.);
        let initial = simulate(ReplayInput::Poses(&[slot(2.)], &tools), BOX);
        let remount = StockTransfer::new(&initial, IDENTITY).unwrap();
        let (stock, _) = sweep_input(
            ReplayInput::Poses(&[slot(1.)], &tools),
            StockSource::Transferred(remount),
            Settings {
                spacing: Some(1.),
                ..Default::default()
            },
            &NEVER_CANCELED,
        )
        .unwrap();
        check_rows(&stock, [65, 7, 8]);
        let grid = Grid::with_dims(stock.grid.min, stock.grid.max, [65, 7, 8]).unwrap();
        let index = stock.engagement_index();
        assert!(matches!(index.sample_row(grid, 3, 5)[32], Material::Air));
        assert!(matches!(
            index.sample_row(grid, 3, 3)[32],
            Material::Removed { .. }
        ));
        assert!(matches!(index.sample_row(grid, 3, 1)[32], Material::Stock));
    }

    #[test]
    fn thin_floor_survives_until_the_deeper_pass_and_is_air_on_recut() {
        let moves = [
            pass(pose(-1., 2., 2.25), pose(9., 2., 2.25), 0.),
            pass(pose(9., 2., 2.2), pose(-1., 2., 2.2), 10.),
            pass(pose(-1., 2., 2.2), pose(9., 2., 2.2), 20.),
        ];
        let stock = simulate(
            ReplayInput::Poses(&moves, &BTreeMap::from([(1, cutter())])),
            BOX,
        );
        let index = stock.engagement_index();
        assert!(std::ptr::eq(index.stock(), &stock));
        // Both transverse witnesses sit at z = 2.5, above the first floor.
        let probe = [4., 2., 2.24];
        assert!(index.contains_before_contact(probe, 14., 7));
        assert!(!index.contains_before_contact(probe, 14.001, 7));
        assert!(!index.contains_before_contact(probe, 24., 7));
        assert!(!index.contains_before_contact([4., 2., 2.26], 14., 7));
        assert!(index.contains_before_contact([4., 2., 2.19], 30., 7));
    }

    #[test]
    fn a_probe_can_first_be_cut_in_the_last_partial_leaf() {
        let moves: Vec<_> = (0..=20)
            .map(|i| {
                let z = 3. - f64::from(i) * 0.05;
                pass(pose(-1., 2., z), pose(9., 2., z), f64::from(i) * 10.)
            })
            .collect();
        let stock = simulate(
            ReplayInput::Poses(&moves, &BTreeMap::from([(1, cutter())])),
            BOX,
        );
        let index = stock.engagement_index();
        for i in 0..=20 {
            let point = [4., 2., 3.02 - f64::from(i) * 0.05];
            let hit = f64::from(i) * 10. + 4.;
            assert!(index.contains_before_contact(point, hit, 7));
            assert!(!index.contains_before_contact(point, hit + 0.001, 7));
        }
    }

    struct Chords;

    impl MoveClock for Chords {
        fn time_at(&self, _: usize, fraction: f64) -> f64 {
            100. * fraction * fraction
        }
    }

    impl MachineMoves for Chords {
        fn clock(&self) -> Arc<dyn MoveClock> {
            Arc::new(Chords)
        }

        fn records(&self) -> Vec<MoveRecord> {
            vec![MoveRecord {
                op: None,
                line: 42,
                source: None,
                noncutting_feed: false,
            }]
        }

        fn compile(
            &self,
            sweeps: &mut SweepCompiler<'_>,
            _: &AtomicBool,
        ) -> Result<(), SweepError> {
            let a = pose(-1., 3.2, 2.);
            let b = pose(9., 3.2, 2.);
            let c = pose(9., 2.1, 2.);
            let d = pose(-1., 2.1, 2.);
            for (from, to, fractions) in
                [(a, b, [0., 0.25]), (b, c, [0.25, 0.5]), (c, d, [0.5, 1.])]
            {
                sweeps.span(
                    0,
                    SweepSpan {
                        motion: 0,
                        line: 42,
                        rapid: false,
                        rotary: false,
                        fractions,
                        from,
                        to,
                    },
                )?;
            }
            Ok(())
        }
    }

    #[test]
    fn line_uses_the_actual_chord_and_nonlinear_clock() {
        let stock = simulate(ReplayInput::Machine(&Chords, &[cutter()]), BOX);
        let index = stock.engagement_index();
        let point = [4., 2.1, 3.];
        // The first chord hits the projected y=2.5 witnesses only.
        // The return first reaches the probe at fraction 0.5 + 0.5 * 0.4.
        assert!(index.contains_before_contact(point, 49., 42));
        assert!(!index.contains_before_contact(point, 49.001, 42));
        assert!(!index.contains_before_contact(point, 49.00000001, 41));
        assert!(!index.contains_before_contact([4., 3.2, 3.], 49., 42));
    }

    #[test]
    fn rotating_flank_cuts_the_wedge_but_leaves_the_inner_hole() {
        let at = |angle: f64| {
            let axis = [0., chipwise_trig::cos(angle), chipwise_trig::sin(angle)];
            Pose {
                tip: scale(axis, 10.),
                axis,
            }
        };
        let stock = simulate(
            ReplayInput::Poses(
                &[pass(at(0.), at(0.4), 0.)],
                &BTreeMap::from([(1, cutter())]),
            ),
            StockShape::Box {
                min: [-2., 8., -2.],
                max: [2., 16., 8.],
            },
        );
        assert!(stock.sweeps.iter().any(|s| s.sweep.is_turn()));
        check_rows(&stock, [67, 19, 13]);
        let index = stock.engagement_index();
        let point = scale(at(0.2).axis, 11.);
        let hit = 10. * (0.2 - chipwise_trig::asin(1. / 11.)) / 0.4;
        assert!(index.contains_before_contact(point, hit, 7));
        assert!(!index.contains_before_contact(point, hit + 0.001, 7));
        assert!(index.contains_before_contact([0., 9.3, 2.], 11., 7));
    }

    #[test]
    fn tilting_probes_match_the_unpruned_clock_on_both_sides_of_a_span() {
        let a = pose(1.5, 1.0, 0.3);
        let (sin, cos) = chipwise_trig::sin_cos(0.03);
        let b = Pose {
            tip: [3.0, 1.8, 0.4],
            axis: [sin, 0.0, cos],
        };
        let stock = simulate(
            ReplayInput::Poses(&[pass(a, b, 2.0)], &BTreeMap::from([(1, cutter())])),
            BOX,
        );
        let index = stock.engagement_index();
        assert!(stock.sweeps.iter().any(|s| s.sweep.is_tilting()));
        let mut cut = 0;
        let mut retained = 0;
        for y in 0..13 {
            for x in 0..17 {
                let point = [f64::from(x) * 0.3 + 0.1, f64::from(y) * 0.3 + 0.1, 2.7];
                for time in [1.0, 2.0, 2.00001, 4.0, 7.0, 11.9, 12.0, 12.00001, 20.0] {
                    for line in [6, 7] {
                        let removed = stock.sweeps.iter().any(|record| {
                            if !inside(point, record.sweep.min, record.sweep.max) {
                                return false;
                            }
                            let Some(fraction) = record.sweep.probe_contact(point) else {
                                return false;
                            };
                            let mut progress = record.f0 + fraction * (record.f1 - record.f0);
                            let movement = &stock.moves[record.motion];
                            if movement.line == line {
                                progress = (progress + 1e-9).min(record.f1);
                            }
                            movement.time_at(progress) < time
                        });
                        assert_eq!(index.contains_before_contact(point, time, line), !removed);
                        cut += usize::from(removed);
                        retained += usize::from(!removed);
                    }
                }
            }
        }
        assert!(cut > 0 && retained > 0);
        check_rows(&stock, [65, 11, 9]);
    }

    #[test]
    fn empty_history_keeps_the_original_blank_and_excludes_invalid_points() {
        let cylinder = StockShape::Cylinder {
            start: [0.; 3],
            end: [0., 0., 4.],
            radius: 4.,
        };
        let stock = simulate(ReplayInput::Poses(&[], &BTreeMap::new()), cylinder);
        // The coarse original rays cannot resolve this rim. Check the
        // analytic blank at each new point, on both sides of the wall.
        let display = Grid::with_dims([-4., -4., 0.], [4., 4., 4.], [67, 37, 5]).unwrap();
        let index = stock.engagement_index();
        let mut differing = 0;
        for y in 0..display.dims[1] {
            for (x, sample) in index.sample_row(display, y, 2).iter().enumerate() {
                let p = display.point([x, y, 2]);
                let solid = chipwise_trig::hypot(p[0], p[1]) <= 4.;
                assert_eq!(solid, matches!(sample, Material::Stock));
                differing += usize::from(
                    solid
                        != matches!(
                            stock.material(p, stock.grid.coord_index(p)),
                            Material::Stock
                        ),
                );
            }
        }
        assert!(differing > 0);
        assert!(index.contains_before_contact([0., 0., 2.], 10., 0));
        assert!(!index.contains_before_contact([3.5, 3.5, 2.], 10., 0));
        assert!(!index.contains_before_contact([0., 0., 4.], 10., 0));
        assert!(!index.contains_before_contact([f64::NAN, 0., 0.], 10., 0));
    }
}
