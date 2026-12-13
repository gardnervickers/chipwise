//! Stations a straight fed run can do without: those on the line a post
//! writes through them.
#![warn(missing_docs)]

use std::ops::Range;

use chipwise_geom::{
    Curve3, Vec3,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_toolpath::{CompensationChange, CompensationSide, Feed, Move, MoveKind};
use chipwise_tools::RotarySide;

use crate::{
    Joints, Kinematics, MachineModel, Setup, WorkFrame, joint_delta, norm, precision::PostPrecision,
};

/// The linear words every post that can run a machine states for a
/// part-frame tip while the machine holds its rotaries.
///
/// A fixed-axis machine and a controller with tool-centre-point control are
/// told the tip in the work frame. A post that applies the kinematics of a
/// single rotary itself states the linear axes behind it instead, which
/// depend on the angle held and, under a head, on the gauge length. The post
/// is not known where a path is planned or lowered, so a claim about the
/// words holds only where it holds in each of these statements.
#[derive(Clone, Copy)]
pub struct LinearWords<'a> {
    frame: WorkFrame,
    pivot: Option<Pivot<'a>>,
    precision: PostPrecision,
}

/// What a post without tool-centre-point control applies.
#[derive(Clone, Copy)]
struct Pivot<'a> {
    /// The machine mounted at the work frame, as a post has it.
    kin: &'a dyn Kinematics,
    held: Joints,
    gauge: f64,
}

/// One way a post states a tip.
#[derive(Clone, Copy)]
enum Statement<'a> {
    Tip,
    Carriage(Pivot<'a>),
}

/// A stated point, and how far a post's own arithmetic may land from it.
type Stated = (Vec3, f64);

/// A span's moves, and the ends of each one that is a line the words state.
type Lines<'m> = (&'m [Move], &'m [Option<(Vec3, Vec3)>]);

impl LinearWords<'static> {
    /// The words a machine and its mounting state by themselves, whatever
    /// posts the program: only those of a machine with no rotary. With
    /// rotaries a pivot post's words depend on the angles held, and whether
    /// the rotaries hold between two stations is settled only in lowering.
    pub fn of_mounting(
        machine: &MachineModel,
        setup: &Setup,
        tolerance: ToleranceBudget,
    ) -> Option<Self> {
        if !machine.rotaries().is_empty() {
            return None;
        }
        Some(Self {
            frame: WorkFrame::new(setup.work_from_part).ok()?,
            pivot: None,
            precision: PostPrecision::new(tolerance.share(ToleranceStage::Post))
                .including_coarser_grids(),
        })
    }
}

impl<'a> LinearWords<'a> {
    /// The words while `kin`, the machine mounted at the work frame, holds
    /// its rotaries at `held`. `None` where a statement is not known: a
    /// pivot post swings a tool carried by a head through its gauge length,
    /// which the setup may not give.
    pub(crate) fn held(
        frame: WorkFrame,
        kin: &'a dyn Kinematics,
        held: Joints,
        gauge: Option<f64>,
        tolerance: ToleranceBudget,
    ) -> Option<Self> {
        // Posts apply the kinematics themselves only about a single rotary.
        let pivot = match kin.rotary() {
            [rotary] => Some(Pivot {
                kin,
                held,
                gauge: if rotary.moves == RotarySide::Table {
                    gauge.unwrap_or_default()
                } else {
                    gauge?
                },
            }),
            _ => None,
        };
        Some(Self {
            frame,
            pivot,
            precision: PostPrecision::new(tolerance.share(ToleranceStage::Post))
                .including_coarser_grids(),
        })
    }

    /// The index of the first move of each straight run in `moves`, a
    /// constant-axis span along the part-frame tool `axis`.
    ///
    /// A run is fed moves of one kind, feed and tag that every post writes
    /// along one linear word. Every other word is the same at each
    /// supported precision, so one block from the
    /// run's start to its end still passes through each station between. A
    /// cut also keeps its word along the tool axis.
    pub fn runs(&self, axis: Vec3, moves: &[Move]) -> Vec<usize> {
        let statements: Vec<_> = [Statement::Tip]
            .into_iter()
            .chain(self.pivot.map(Statement::Carriage))
            .map(|statement| (statement, self.spindle(statement, axis)))
            .collect();
        let lines = fed_lines(moves);
        let span = (moves, lines.as_slice());
        let mut starts: Vec<usize> = Vec::new();
        for next in 0..moves.len() {
            if let Some(&start) = starts.last() {
                let before = starts
                    .len()
                    .checked_sub(2)
                    .map(|run| (starts[run], start - 1));
                let (first, last, arriving) = (&moves[start], &moves[next - 1], &moves[next]);
                if first.kind == arriving.kind
                    && first.feed == arriving.feed
                    && first.tag == arriving.tag
                    && last.curve.end() == arriving.curve.start()
                    && statements.iter().all(|&(statement, spindle)| {
                        self.extends(statement, spindle, span, start..next, before)
                    })
                {
                    continue;
                }
            }
            starts.push(next);
        }
        starts
    }

    /// Whether `statement` writes the move after `run` along the run's
    /// line. `before` is the run ahead of this one.
    fn extends(
        &self,
        statement: Statement<'_>,
        spindle: usize,
        span: Lines<'_>,
        run: Range<usize>,
        before: Option<(usize, usize)>,
    ) -> bool {
        let (moves, _) = span;
        let next = run.end;
        let (Some([a, b]), Some([_, c])) = (
            self.ends(statement, spindle, span, run.start, next - 1),
            self.ends(statement, spindle, span, next, next),
        ) else {
            return false;
        };
        let noise = a.1.max(b.1).max(c.1);
        let (a, b, c) = (a.0, b.0, c.0);
        let along = (b - a).abs().max_position();
        let sign = b[along] - a[along];
        // At a non-obtuse join, increasing either adjacent chord length cannot
        // decrease the three-point radius. Keep the original cuts at other joins.
        let can_extend = |first: usize, last: usize| {
            moves[first].kind != MoveKind::Cut
                || self
                    .ends(statement, spindle, span, first, last)
                    .is_some_and(|[(a, noise), (b, other)]| {
                        self.alike(&[a[along], b[along]], noise.max(other))
                            || (b[along] - a[along]) * sign > 0.0
                    })
        };
        (0..3)
            .filter(|&i| i != along)
            .all(|i| self.alike(&[a[i], b[i], c[i]], noise))
            && sign * (c[along] - b[along]) > 0.0
            && (moves[next].kind == MoveKind::Link
                || along != spindle
                    && before.is_none_or(|(first, last)| can_extend(first, last))
                    && (next + 1 == moves.len() || can_extend(next + 1, next + 1)))
    }

    /// Where `statement` puts the ends of the straight feed from the start
    /// of move `first` to the end of move `last`: one move, or a run. The
    /// ends of a cut share their word along the tool axis.
    fn ends(
        &self,
        statement: Statement<'_>,
        spindle: usize,
        (moves, lines): Lines<'_>,
        first: usize,
        last: usize,
    ) -> Option<[Stated; 2]> {
        let (from, _) = lines[first]?;
        let (_, to) = lines[last]?;
        let ends = [from, to].map(|tip| self.stated(statement, tip));
        let [(a, noise), (b, other)] = ends;
        (moves[first].kind == MoveKind::Link
            || self.alike(&[a[spindle], b[spindle]], noise.max(other)))
        .then_some(ends)
    }

    fn stated(&self, statement: Statement<'_>, tip: Vec3) -> Stated {
        let work = self.frame.work_point(tip.to_array());
        // An equivalent mounting can move even an exact tie to the other
        // side of a rounding boundary. Account for frame arithmetic on
        // every machine, including when this mounting is the identity.
        let scale = 1.0 + tip.abs().max_element() + Vec3::from_array(work).abs().max_element();
        let uncertainty = |reach| 32.0 * f64::EPSILON * (scale + reach);
        match statement {
            Statement::Tip => (Vec3::from_array(work), uncertainty(0.0)),
            // A pivot post interpolates each block between its ends before
            // it applies the kinematics, so its point is this one only to
            // within the rounding of that arithmetic.
            Statement::Carriage(pivot) => {
                let [x, y, z] = work;
                let [.., a, b, c] = pivot.held;
                let commanded = [x, y, z, a, b, c];
                let [u, v, w, ..] = pivot.kin.joints_for_tip(work, commanded, pivot.gauge);
                let reach = pivot.gauge.abs()
                    + pivot
                        .kin
                        .rotary()
                        .iter()
                        .map(|axis| norm(axis.center))
                        .sum::<f64>();
                let carriage = Vec3::new(u, v, w);
                (carriage, uncertainty(reach + carriage.abs().max_element()))
            }
        }
    }

    /// The word nearest the tool axis in `statement`.
    fn spindle(&self, statement: Statement<'_>, axis: Vec3) -> usize {
        let work = self.frame.work_vector(axis.to_array());
        let stated = match statement {
            Statement::Tip => work,
            Statement::Carriage(pivot) => joint_delta(pivot.kin, work, pivot.held),
        };
        Vec3::from_array(stated).abs().max_position()
    }

    /// Whether a post states all the values as one word at each precision
    /// the rounding share admits, wherever within `noise` it computes them.
    fn alike(&self, values: &[f64], noise: f64) -> bool {
        // Decimal rounding is monotone. Checking both extremes covers the
        // entire interval without allocating inside the station walk.
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for &value in values {
            if !value.is_finite() {
                return false;
            }
            lo = lo.min(value);
            hi = hi.max(value);
        }
        self.precision.same_linear_word(&[lo - noise, hi + noise])
    }
}

/// The ends of each move of a span that is a straight cut or fed link whose
/// words state its own tip path. The controller offsets a move under
/// cutter compensation, and every move from the lead that switches wear
/// compensation on to the lead that switches it off.
fn fed_lines(moves: &[Move]) -> Vec<Option<(Vec3, Vec3)>> {
    let mut wear = false;
    moves
        .iter()
        .map(|motion| {
            let offset = wear || motion.tag.wear.is_some();
            if let Some(change) = motion.tag.wear {
                wear = change != CompensationChange::Off;
            }
            let Curve3::Line { from, to } = motion.curve else {
                return None;
            };
            (!offset
                && matches!(motion.kind, MoveKind::Cut | MoveKind::Link)
                && motion.feed != Feed::Rapid
                && motion.tag.compensation == CompensationSide::Off)
                .then_some((from, to))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chipwise_tools::RotaryAxis;

    use super::*;
    use crate::{IDENTITY, Joint, RotaryChain, XYZ, Xyz};

    const FINISHING: ToleranceBudget = ToleranceBudget::finishing();

    fn rotary(name: &str, axis: [f64; 3], moves: RotarySide, center: [f64; 3]) -> RotaryAxis {
        RotaryAxis {
            name: name.into(),
            axis,
            parallel_to: None,
            moves,
            center,
            sign: 1.0,
            wrapped: false,
            min: -720.0,
            max: 720.0,
            continuous: false,
            winding_limit_deg: None,
            prefer_unwound: false,
            max_velocity: Some(180.0),
            max_acceleration: Some(600.0),
        }
    }

    fn chain(rotaries: Vec<RotaryAxis>) -> RotaryChain {
        RotaryChain::new(IDENTITY, XYZ.map(Joint::new), rotaries).unwrap()
    }

    fn table_a() -> RotaryChain {
        chain(vec![rotary(
            "A",
            [1., 0., 0.],
            RotarySide::Table,
            [0., 0., 20.],
        )])
    }

    /// A row of moves from `start` through stations `along` a direction.
    fn row(kind: MoveKind, start: Vec3, direction: Vec3, along: &[f64]) -> Vec<Move> {
        along
            .windows(2)
            .map(|pair| Move {
                curve: Curve3::Line {
                    from: start + direction * pair[0],
                    to: start + direction * pair[1],
                },
                kind,
                feed: Feed::PerMinute(600.0),
                tag: Default::default(),
            })
            .collect()
    }

    fn held<'a>(kin: &'a dyn Kinematics, held: Joints, gauge: Option<f64>) -> LinearWords<'a> {
        LinearWords::held(WorkFrame::identity(), kin, held, gauge, FINISHING).unwrap()
    }

    const STATIONS: [f64; 4] = [0.0, 2.0, 6.0, 11.0];

    /// The part point a table at `angle` degrees about X puts under the
    /// carriage point, so that the pivot words of a row from it are short
    /// decimals well inside their rounding cells.
    fn under(kin: &dyn Kinematics, carriage: [f64; 3], angle: f64) -> Vec3 {
        let [x, y, z] = carriage;
        Vec3::from_array(kin.forward([x, y, z, angle, 0.0, 0.0]).tip)
    }

    /// With the table held, a row along its axis is one word in the tip's
    /// own coordinates and in the linear axes behind the pivot, at a quarter
    /// turn and at an angle that mixes Y and Z. A row across the axis is
    /// one tip word but two pivot words at the oblique angle, so its
    /// stations stay: a pivot post would write a different line.
    #[test]
    fn a_held_table_joins_only_rows_that_every_post_writes_along_one_word() {
        let kin = table_a();
        for angle in [90.0, 30.0, -200.0] {
            let index = [0.0, 0.0, 0.0, angle, 0.0, 0.0];
            let words = held(&kin, index, None);
            let tool = Vec3::from_array(kin.forward(index).axis);
            let start = under(&kin, [4.0, 7.0, 32.0], angle);
            let along = row(MoveKind::Cut, start, Vec3::X, &STATIONS);
            assert_eq!(words.runs(tool, &along), [0], "A{angle}");
            let across = row(MoveKind::Link, start, Vec3::Y, &STATIONS);
            let expected: &[usize] = if angle == 90.0 { &[0] } else { &[0, 1, 2] };
            assert_eq!(words.runs(tool, &across), expected, "A{angle}");
        }
    }

    /// Two rotaries post only with tool-centre-point control, which is told
    /// the tip in the work frame wherever the rotaries hold: the row across
    /// the tilt axis that a pivot post would break is one word there.
    #[test]
    fn two_rotaries_state_only_the_tip() {
        let kin = chain(vec![
            rotary("C", [0., 0., 1.], RotarySide::Table, [0., 0., 25.]),
            rotary("A", [1., 0., 0.], RotarySide::Table, [0., 0., 20.]),
        ]);
        let index = [0.0, 0.0, 0.0, 30.0, 0.0, 40.0];
        let words = held(&kin, index, None);
        let tool = Vec3::from_array(kin.forward(index).axis);
        let start = Vec3::new(4.0, 7.0, 32.0);
        for direction in [Vec3::X, Vec3::Y] {
            let cuts = row(MoveKind::Cut, start, direction, &STATIONS);
            assert_eq!(words.runs(tool, &cuts), [0], "{direction}");
        }
        let fixed = Xyz::new(IDENTITY).unwrap();
        let words = held(&fixed, [0.0; 6], None);
        let cuts = row(MoveKind::Cut, start, Vec3::Y, &STATIONS);
        assert_eq!(words.runs(Vec3::Z, &cuts), [0]);
    }

    /// A head swings the tool through its gauge length, so the linear axes
    /// a pivot post states are unknown without it. With it they are the tip
    /// moved by one offset, and the rows join as the tip's do.
    #[test]
    fn a_head_pivot_needs_the_gauge_length_to_state_its_words() {
        let kin = chain(vec![rotary(
            "B",
            [0., 1., 0.],
            RotarySide::Head,
            [0., 0., 12.],
        )]);
        let index = [0.0, 0.0, 0.0, 0.0, 90.0, 0.0];
        let frame = WorkFrame::identity();
        assert!(LinearWords::held(frame, &kin, index, None, FINISHING).is_none());
        let words = held(&kin, index, Some(30.0));
        let tool = Vec3::from_array(kin.forward(index).axis);
        let start = Vec3::new(4.0, 7.0, 32.0);
        let cuts = row(MoveKind::Cut, start, Vec3::Y, &STATIONS);
        assert_eq!(words.runs(tool, &cuts), [0]);
        // The tool lies along X at this index: a cut along it keeps its
        // stations and a fed link does not.
        let axial = row(MoveKind::Cut, start, Vec3::X, &STATIONS);
        assert_eq!(words.runs(tool, &axial), [0, 1, 2]);
        let lift = row(MoveKind::Link, start, Vec3::X, &STATIONS);
        assert_eq!(words.runs(tool, &lift), [0]);
        // A table turns no tool, so its words need no gauge length.
        assert!(LinearWords::held(frame, &table_a(), [0.0; 6], None, FINISHING).is_some());
    }

    /// Even a command lowered to finishing precision may be posted with a
    /// different budget. A coarser grid can expose a previously hidden step.
    #[test]
    fn independent_posting_cannot_erase_a_rounding_boundary() {
        let fixed = Xyz::new(IDENTITY).unwrap();
        let words = held(&fixed, [0.; 6], None);
        for boundary in [0.0005, -0.005] {
            let mut cuts = row(
                MoveKind::Cut,
                Vec3::new(0., boundary - 1e-12, 0.),
                Vec3::X,
                &[0., 2., 6.],
            );
            let middle = Vec3::new(2., boundary + 1e-12, 0.);
            cuts[0].curve = Curve3::line(cuts[0].curve.start(), middle).unwrap();
            cuts[1].curve = Curve3::line(middle, cuts[1].curve.end()).unwrap();
            assert_eq!(words.runs(Vec3::Z, &cuts), [0, 1]);
        }
    }

    /// A rounding tie can split words in either a mounting or a pivot.
    /// An equal coordinate safely inside the cell still joins in both.
    #[test]
    fn a_pivot_word_within_its_arithmetic_of_a_tie_keeps_the_stations() {
        let kin = table_a();
        let pivot = held(&kin, [0.0; 6], None);
        let fixed = Xyz::new(IDENTITY).unwrap();
        let tip = held(&fixed, [0.0; 6], None);
        for (y, joins) in [(0.00005, false), (0.44, true)] {
            let links = row(MoveKind::Link, Vec3::new(0.0, y, 0.0), Vec3::X, &STATIONS);
            let expected: &[usize] = if joins { &[0] } else { &[0, 1, 2] };
            assert_eq!(tip.runs(Vec3::Z, &links), expected, "{y}");
            assert_eq!(pivot.runs(Vec3::Z, &links), expected, "{y}");
        }
    }

    /// A station where the kind, feed or tag changes, or where the next
    /// move does not start, begins a new run in every statement. A cut
    /// keeps its own length before a cut that turns back or that the
    /// controller offsets, and rapids are never joined.
    #[test]
    fn stations_that_change_the_command_stay() {
        let kin = table_a();
        let words = held(&kin, [0.0, 0.0, 0.0, 90.0, 0.0, 0.0], None);
        let tool = Vec3::from_array(kin.forward([0.0, 0.0, 0.0, 90.0, 0.0, 0.0]).axis);
        let start = under(&kin, [4.0, 7.0, 32.0], 90.0);
        let cuts = || row(MoveKind::Cut, start, Vec3::X, &STATIONS);
        assert_eq!(words.runs(tool, &cuts()), [0]);
        let edits: [fn(&mut Move); 4] = [
            |motion| motion.kind = MoveKind::Link,
            |motion| motion.feed = Feed::PerMinute(300.0),
            |motion| motion.tag.pass = Some(7),
            |motion| {
                let Curve3::Line { from, to } = &mut motion.curve else {
                    unreachable!()
                };
                *from += Vec3::X * 0.5;
                *to += Vec3::X * 0.5;
            },
        ];
        for (case, edit) in edits.into_iter().enumerate() {
            let mut moves = cuts();
            edit(&mut moves[2]);
            assert_eq!(words.runs(tool, &moves), [0, 2], "case {case}");
        }
        let mut offset = cuts();
        offset[2].tag.compensation = CompensationSide::Left;
        assert_eq!(words.runs(tool, &offset), [0, 1, 2]);
        let back = row(MoveKind::Cut, start, Vec3::X, &[0.0, 2.0, 6.0, 4.0]);
        assert_eq!(words.runs(tool, &back), [0, 1, 2]);
        let rapids: Vec<_> = cuts()
            .into_iter()
            .map(|motion| Move {
                kind: MoveKind::Rapid,
                feed: Feed::Rapid,
                ..motion
            })
            .collect();
        assert_eq!(words.runs(tool, &rapids), [0, 1, 2]);
    }

    /// From the lead that switches wear compensation on to the lead that
    /// switches it off the controller offsets the path, so the words are
    /// not the tip's and the cuts keep their stations. Past it the same
    /// line joins.
    #[test]
    fn cuts_under_wear_compensation_keep_their_stations() {
        let fixed = Xyz::new(IDENTITY).unwrap();
        let words = held(&fixed, [0.0; 6], None);
        let stations = [0.0, 2.0, 6.0, 11.0, 13.0, 17.0, 22.0];
        let mut moves = row(MoveKind::Cut, Vec3::ZERO, Vec3::X, &stations);
        for (lead, change) in [(0, CompensationChange::Left), (3, CompensationChange::Off)] {
            moves[lead].kind = MoveKind::Lead;
            moves[lead].tag.wear = Some(change);
        }
        assert_eq!(words.runs(Vec3::Z, &moves), [0, 1, 2, 3, 4]);
    }
}
