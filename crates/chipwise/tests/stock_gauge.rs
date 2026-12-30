//! A virtual bore gauge built solely on the public, clock-specific stock API.
//! Lengths are clipped to the requested chord. They say nothing about bore
//! diameter, surface finish, wall connectivity off the chord or tool reach.

use chipwise::replay::{
    Presence, StockAt, StockDomain, StockInterval, StockLimits, StockMeasurement, StockMetric,
    StockReport, StockRequest, StockStop, StockUnits,
};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
struct GaugeRequest {
    // Exactly one local coordinate varies. Either endpoint may be in air.
    chord: StockDomain,
    sliver: StockDomain,
    width_mm: f64,
    source_precision_mm: Option<f64>,
}

impl GaugeRequest {
    fn queries(self) -> Result<Queries, StockStop> {
        let chord = self.chord;
        let mut positive_axes = (0..3).filter(|&i| chord.local.min[i] < chord.local.max[i]);
        let axis = positive_axes.next().ok_or(StockStop::Invalid)?;
        if positive_axes.next().is_some()
            || !self.width_mm.is_finite()
            || self.width_mm < 0.0
            || self
                .source_precision_mm
                .is_some_and(|p| !p.is_finite() || p < 0.0)
            || (0..3).any(|i| {
                !chord.local.min[i].is_finite()
                    || !chord.local.max[i].is_finite()
                    || chord.local.min[i] > chord.local.max[i]
            })
        {
            return Err(StockStop::Invalid);
        }

        // Reverse along the same segment without moving the origin or
        // reconstructing world endpoints. Reverse a fixed transverse
        // coordinate too, to preserve handedness.
        let mut reversed = chord;
        for i in [axis, (axis + 1) % 3] {
            reversed.axes[i] = chord.axes[i].map(|x| -x);
            reversed.local.min[i] = -chord.local.max[i];
            reversed.local.max[i] = -chord.local.min[i];
        }
        let anchor = |mut segment: StockDomain| {
            segment.local.max = segment.local.min;
            segment
        };
        let request = |domain, metric| StockRequest {
            domain,
            metric,
            source_precision_mm: self.source_precision_mm,
        };
        let attached = StockMetric::Attached {
            width: self.width_mm,
        };
        let extent = chord.local.max[axis] - chord.local.min[axis];
        if !extent.next_up().is_finite() {
            return Err(StockStop::Invalid);
        }
        Ok(Queries {
            requests: [
                request(anchor(chord), StockMetric::Any),
                request(anchor(reversed), StockMetric::Any),
                request(self.sliver, StockMetric::All),
                request(chord, attached),
                request(reversed, attached),
                request(
                    chord,
                    StockMetric::Measure {
                        width: self.width_mm,
                    },
                ),
            ],
            extent_mm: StockInterval {
                low: extent.next_down().max(0.0),
                high: extent.next_up(),
            },
        })
    }
}

struct Queries {
    // Keep the points and sliver ahead of the refinements in the shared budget.
    requests: [StockRequest<'static>; 6],
    extent_mm: StockInterval,
}

#[derive(Debug)]
enum GaugeError {
    Stock(StockStop),
    Superseded,
}

impl From<StockStop> for GaugeError {
    fn from(stop: StockStop) -> Self {
        Self::Stock(stop)
    }
}

struct PendingGauge {
    reports: [StockReport<'static>; 6],
}

impl PendingGauge {
    fn inspect(
        at: &StockAt<'_>,
        request: GaugeRequest,
        generation: u64,
        limits: StockLimits,
        canceled: &AtomicBool,
    ) -> Result<Self, GaugeError> {
        if canceled.load(Ordering::Acquire) {
            return Err(StockStop::Canceled.into());
        }
        let [start, end, sliver, from_start, from_end, total] = request.queries()?.requests;
        let mut session = at.inspection(generation, limits, canceled)?;
        Ok(Self {
            reports: [
                session.inspect(start)?,
                session.inspect(end)?,
                session.inspect(sliver)?,
                session.inspect(from_start)?,
                session.inspect(from_end)?,
                session.inspect(total)?,
            ],
        })
    }

    fn deliver(
        &self,
        current_at: &StockAt<'_>,
        current_request: GaugeRequest,
        current_generation: u64,
        limits: StockLimits,
        canceled: &AtomicBool,
    ) -> Result<Gauge, GaugeError> {
        if canceled.load(Ordering::Acquire) {
            return Err(StockStop::Canceled.into());
        }
        let queries = current_request.queries()?;
        if !self
            .reports
            .iter()
            .zip(queries.requests)
            .all(|(report, request)| {
                report.matches(current_at, request, current_generation, limits)
            })
        {
            return Err(GaugeError::Superseded);
        }

        let [start, end, sliver, from_start, from_end, total] =
            self.reports.each_ref().map(|report| report.result);
        let source_precision = current_request.source_precision_mm;
        let remaining = length(total, source_precision);
        let air = remaining.map(|remaining| {
            // Interval subtraction with outward rounding. Clamp by mathematical
            // nonnegativity and the outward upper bound on the chord extent.
            let extent = queries.extent_mm;
            let low = (extent.low - remaining.mm.high).next_down().max(0.0);
            let high = (extent.high - remaining.mm.low)
                .next_up()
                .clamp(0.0, extent.high);
            Length {
                mm: StockInterval { low, high },
                achieved: low == high || (high - low).next_up() <= current_request.width_mm,
            }
        });
        let gauge = Gauge {
            from_start: attachment(start, from_start, source_precision),
            from_end: attachment(end, from_end, source_precision),
            remaining,
            air,
            sliver: sliver_status(sliver, source_precision),
            diagnostics: [start, end, sliver, from_start, from_end, total],
        };
        if canceled.load(Ordering::Acquire) {
            return Err(StockStop::Canceled.into());
        }
        Ok(gauge)
    }
}

#[derive(Clone, Copy, Debug)]
struct Length {
    mm: StockInterval,
    achieved: bool,
}

#[derive(Debug)]
enum Attachment {
    Anchored { length: Length, censored: bool },
    Unattached,
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
enum Sliver {
    Clear,
    Solid,
    Mixed,
    Material,
    Unknown,
}

#[derive(Debug)]
struct Gauge {
    from_start: Attachment,
    from_end: Attachment,
    remaining: Option<Length>,
    // Sum of all air along the chord, including an end when it is in air.
    // This is the intervening air width if both ends are anchored.
    air: Option<Length>,
    sliver: Sliver,
    // Per query source precision, witnesses and limiting reason. In query order.
    diagnostics: [StockMeasurement; 6],
}

fn source_acceptable(result: StockMeasurement, requested: Option<f64>) -> bool {
    requested.is_none() || result.source_met == Some(true)
}

fn length(result: StockMeasurement, source_precision: Option<f64>) -> Option<Length> {
    if !source_acceptable(result, source_precision) || result.units != Some(StockUnits::Mm) {
        return None;
    }
    result.interval.map(|mm| Length {
        mm,
        achieved: result.achieved,
    })
}

fn attachment(
    anchor: StockMeasurement,
    result: StockMeasurement,
    source_precision: Option<f64>,
) -> Attachment {
    if !source_acceptable(anchor, source_precision) {
        return Attachment::Unknown;
    }
    match anchor.any {
        Presence::Clear => Attachment::Unattached,
        Presence::Material => match length(result, source_precision) {
            Some(length) => Attachment::Anchored {
                length,
                censored: result.censored,
            },
            None => Attachment::Unknown,
        },
        Presence::Unknown => Attachment::Unknown,
    }
}

fn sliver_status(result: StockMeasurement, source_precision: Option<f64>) -> Sliver {
    if !source_acceptable(result, source_precision) {
        return Sliver::Unknown;
    }
    match (result.any, result.all) {
        (Presence::Clear, _) => Sliver::Clear,
        (_, Some(true)) => Sliver::Solid,
        (Presence::Material, Some(false)) => Sliver::Mixed,
        (Presence::Material, None) => Sliver::Material,
        (Presence::Unknown, _) => Sliver::Unknown,
    }
}

#[cfg(test)]
mod fixture {
    use chipwise::brep::{Curve, PartBuilder, Surface, Use};
    use chipwise::frame::{Frame, setup_frame};
    use chipwise::job::{Origin, OriginZ, Setup, SetupAxes, SetupAxis, SetupFixture, Stock};
    use chipwise::replay::{DecodedCursor, Replay, ReplayInput, StockAt};
    use chipwise::{Error, Job, Part};
    use chipwise_cam::{ValidatedPaths, ValidatedToolpath};
    use chipwise_gcode::contract::MoveSemantic;
    use chipwise_geom::{Curve3, Unit3};
    use chipwise_post::{PathMode, PostOptions};
    use chipwise_toolpath::{
        Feed, MachineEvent, Move, MoveKind, OpId, Span, SpindleDirection, ToolId, Toolpath,
    };
    use std::collections::BTreeMap;
    use std::sync::atomic::AtomicBool;

    const PASSES_PER_STATION: usize = 96;

    pub(super) enum Timeline {
        Bore,
        EarlyPlunge,
        LatePlunge,
        TwoStationBar,
    }

    pub(super) struct Coupon {
        replay: Replay,
        pub work: Frame,
        pub model_offset: [f64; 3],
        pub approach: usize,
        pub plunge: usize,
        pub retract: usize,
        pub shallow: Option<usize>,
        pub second_station: Option<usize>,
    }

    impl Coupon {
        pub fn build(timeline: Timeline, model_offset: [f64; 3], index: bool) -> Self {
            Self::try_build(timeline, model_offset, index).expect("fixture target")
        }

        pub fn try_build(
            timeline: Timeline,
            model_offset: [f64; 3],
            index: bool,
        ) -> Result<Self, Error> {
            let part = target(|v| std::array::from_fn(|i| v[i] + model_offset[i]))?;
            Ok(Self::with_target(&part, timeline, model_offset, index))
        }

        pub fn siblings() -> [Self; 3] {
            let part = target(|v| v).unwrap();
            [
                Timeline::EarlyPlunge,
                Timeline::LatePlunge,
                Timeline::EarlyPlunge,
            ]
            .map(|timeline| Self::with_target(&part, timeline, [0.; 3], false))
        }

        fn with_target(
            target: &Part,
            timeline: Timeline,
            model_offset: [f64; 3],
            index: bool,
        ) -> Self {
            let p = |v: [f64; 3]| std::array::from_fn(|i| v[i] + model_offset[i]);
            let setup = Setup {
                axes: SetupAxes {
                    x: SetupAxis::along(if index { [0., 1., 0.] } else { [1., 0., 0.] }),
                    z: SetupAxis::along([0., 0., 1.]),
                },
                fixture: Some(SetupFixture::None),
                origin: Origin {
                    z: OriginZ::Custom,
                    custom: Some(p(if index {
                        [0.25, -0.5, 3.375]
                    } else {
                        [0., 0., 3.]
                    })),
                    ..Default::default()
                },
                three_axis: true,
                ..Default::default()
            };
            let setup_id = setup.id.clone();
            let half_stock_x = match timeline {
                Timeline::TwoStationBar => 60.,
                _ => 2.,
            };
            let mut job = Job {
                stock: Stock::Bounds {
                    min: p([-half_stock_x, -2., -1.]),
                    max: p([half_stock_x, 2., 1.]),
                },
                setups: vec![setup],
                post_options: PostOptions {
                    path_mode: PathMode::Exact,
                    g28: false,
                    ..Default::default()
                },
                ..Default::default()
            };
            job.add_operation(
                "facing",
                &setup_id,
                Default::default(),
                None,
                [("tool".into(), serde_json::json!("em2"))]
                    .into_iter()
                    .collect(),
            )
            .unwrap();
            let op = "19701b1c-8dd9-4c93-b6ce-5aa554025267".to_owned();
            job.operations[0].id.clone_from(&op);
            let base = chipwise_cam::plan(target.inner(), job).expect("fixture job");
            let mut paths = ValidatedPaths::default();
            let tool = ToolId("em2".into());
            let linear = |from: [f64; 3], to: [f64; 3], kind| Move {
                curve: Curve3::line(p(from).into(), p(to).into()).unwrap(),
                kind,
                feed: if kind == MoveKind::Rapid {
                    Feed::Rapid
                } else {
                    Feed::PerMinute(60.)
                },
                tag: Default::default(),
            };
            let above = [0., 0., 1.5];
            let shallow = [0., 0., 0.5];
            let side = [0.375, 0., 0.5];
            let bottom = [0., 0., -0.5];
            let approach = linear([1., 0., 1.5], above, MoveKind::Rapid);
            let plunge = linear(above, bottom, MoveKind::Plunge);
            let retract = linear(bottom, above, MoveKind::Retract);
            let to_shallow = linear(above, shallow, MoveKind::Plunge);
            let lateral = || {
                [
                    linear(shallow, side, MoveKind::Cut),
                    linear(side, shallow, MoveKind::Cut),
                ]
            };
            let fixed_axis = |moves| Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            };
            let dwell = || Span::Event(MachineEvent::Dwell { seconds: 0. });
            let mut spans = vec![
                Span::Event(MachineEvent::ToolChange {
                    tool: tool.clone(),
                    number: 1,
                    length_register: 1,
                }),
                Span::Event(MachineEvent::Spindle {
                    rpm: 6000.,
                    direction: SpindleDirection::Cw,
                }),
                fixed_axis(vec![approach]),
            ];
            match timeline {
                Timeline::Bore => {
                    spans.extend([fixed_axis(vec![plunge]), dwell(), fixed_axis(vec![retract])]);
                }
                Timeline::EarlyPlunge => {
                    spans.extend([
                        fixed_axis(vec![plunge]),
                        dwell(),
                        fixed_axis(vec![retract, to_shallow]),
                        fixed_axis(lateral().to_vec()),
                        fixed_axis(vec![linear(shallow, above, MoveKind::Retract)]),
                    ]);
                }
                Timeline::LatePlunge => {
                    spans.extend([
                        fixed_axis(vec![to_shallow]),
                        dwell(),
                        fixed_axis(lateral().to_vec()),
                        fixed_axis(vec![linear(shallow, bottom, MoveKind::Plunge), retract]),
                    ]);
                }
                Timeline::TwoStationBar => {
                    let mut previous = above;
                    for x in [-24., 24.] {
                        let top = [x, 0., 1.5];
                        let low = [x, 0., -0.5];
                        spans.push(fixed_axis(vec![linear(previous, top, MoveKind::Rapid)]));
                        for _ in 0..PASSES_PER_STATION / 8 {
                            let moves = (0..8)
                                .flat_map(|_| {
                                    [
                                        linear(top, low, MoveKind::Plunge),
                                        linear(low, top, MoveKind::Retract),
                                    ]
                                })
                                .collect();
                            spans.extend([fixed_axis(moves), dwell()]);
                        }
                        previous = top;
                    }
                }
            }
            paths.push(
                ValidatedToolpath::restore(
                    Toolpath {
                        op: OpId(op),
                        tool,
                        spans,
                        tolerance: Default::default(),
                    },
                    &Default::default(),
                )
                .expect("validated fixture path"),
            );
            let planned = base.with_toolpaths(BTreeMap::from([(setup_id.clone(), paths)]));
            let work = setup_frame(&planned, Some(&setup_id)).unwrap();
            let canceled = AtomicBool::new(false);
            let replay = Replay::build(ReplayInput {
                setup: &setup_id,
                part: target.inner(),
                planned: &planned,
                operation_names: &BTreeMap::new(),
                previous: None,
                memo: None,
                canceled: &canceled,
                timing: &|_, _| {},
            })
            .expect("fixture replay");
            assert!(
                replay.program.is_some(),
                "fixture did not post: {:?}",
                replay.program_findings
            );
            let select = |semantic| {
                replay
                    .motion
                    .moves
                    .iter()
                    .enumerate()
                    .filter_map(move |(i, movement)| {
                        (movement.semantic == Some(semantic)).then_some(i)
                    })
            };
            let plunge_moves: Vec<_> = select(MoveSemantic::Plunge).collect();
            let plunge = match timeline {
                Timeline::Bore | Timeline::EarlyPlunge | Timeline::TwoStationBar => plunge_moves[0],
                Timeline::LatePlunge => plunge_moves[1],
            };
            let second_station = match timeline {
                Timeline::TwoStationBar => {
                    assert_eq!(plunge_moves.len(), 2 * PASSES_PER_STATION);
                    Some(plunge_moves[PASSES_PER_STATION])
                }
                _ => None,
            };
            let approach = select(MoveSemantic::Rapid)
                .filter(|&i| i < plunge)
                .last()
                .expect("air-only approach");
            let retract = select(MoveSemantic::Retract).next().expect("retract");
            let shallow = select(MoveSemantic::Cut).next();
            assert!(approach < plunge && plunge < retract);
            assert_eq!(
                replay.stock_at(DecodedCursor::End).unwrap().move_count(),
                replay.motion.moves.len()
            );
            Self {
                replay,
                work,
                model_offset,
                approach,
                plunge,
                retract,
                shallow,
                second_station,
            }
        }

        pub fn stock_at(&self, cursor: DecodedCursor) -> StockAt<'_> {
            self.replay.stock_at(cursor).expect("fixture cursor")
        }

        pub fn work_point(&self, point: [f64; 3]) -> [f64; 3] {
            self.work
                .work(std::array::from_fn(|i| point[i] + self.model_offset[i]))
        }
    }

    // A small target below the cut. The authored blank supplies all material
    // for the analytical checks and differs from this part.
    fn target(p: impl Fn([f64; 3]) -> [f64; 3]) -> Result<Part, Error> {
        let mut builder = PartBuilder::new();
        let points = [
            [-0.75, -0.75, -0.95],
            [0.75, -0.75, -0.95],
            [0.75, 0.75, -0.95],
            [-0.75, 0.75, -0.95],
            [-0.75, -0.75, -0.75],
            [0.75, -0.75, -0.75],
            [0.75, 0.75, -0.75],
            [-0.75, 0.75, -0.75],
        ]
        .map(p);
        let vertices = points.map(|xyz| builder.vertex(xyz));
        let mut edges = BTreeMap::new();
        let faces = [
            ([0, 3, 2, 1], [0., 0., -1.], [1., 0., 0.]),
            ([4, 5, 6, 7], [0., 0., 1.], [1., 0., 0.]),
            ([0, 1, 5, 4], [0., -1., 0.], [1., 0., 0.]),
            ([3, 7, 6, 2], [0., 1., 0.], [0., 0., 1.]),
            ([0, 4, 7, 3], [-1., 0., 0.], [0., 0., 1.]),
            ([1, 2, 6, 5], [1., 0., 0.], [0., 1., 0.]),
        ];
        for (index, (corners, normal, x)) in faces.into_iter().enumerate() {
            let boundary = std::array::from_fn::<_, 4, _>(|i| {
                let a = corners[i];
                let b = corners[(i + 1) % 4];
                let (lo, hi) = (a.min(b), a.max(b));
                let edge = *edges.entry((lo, hi)).or_insert_with(|| {
                    builder
                        .edge(Curve::Line, vertices[lo], vertices[hi])
                        .unwrap()
                });
                if a == lo {
                    Use::forward(edge)
                } else {
                    Use::reverse(edge)
                }
            });
            builder
                .face(
                    format!("face-{index}"),
                    Surface::Plane {
                        origin: points[corners[0]],
                        normal,
                        x,
                    },
                    false,
                    &[&boundary],
                )
                .unwrap();
        }
        builder.build("Bore gauge target")
    }
}

use chipwise::replay::DecodedCursor;
use fixture::{Coupon, Timeline};
use std::time::Instant;

fn request(coupon: &Coupon, b: f64, reverse: bool) -> GaugeRequest {
    let mut axes = [[0.6, 0.8, 0.], [-0.8, 0.6, 0.], [0., 0., 1.]];
    if reverse {
        axes[0] = axes[0].map(|x| -x);
        axes[1] = axes[1].map(|x| -x);
    }
    let chord = StockDomain {
        origin: coupon.work_point([-0.8 * b, 0.6 * b, 0.]),
        axes: axes.map(|axis| coupon.work.direction(axis)),
        local: chipwise::replay::StockBounds {
            min: [-1.6, 0., 0.],
            max: [1.6, 0., 0.],
        },
    };
    GaugeRequest {
        chord,
        sliver: StockDomain {
            local: chipwise::replay::StockBounds {
                min: [-0.02, 0., 0.],
                max: [0.02, 0., 0.],
            },
            ..chord
        },
        width_mm: 0.00199,
        source_precision_mm: None,
    }
}

fn run_gauge(at: &StockAt<'_>, request: GaugeRequest, label: &str) -> Gauge {
    let canceled = AtomicBool::new(false);
    let limits = StockLimits::default();
    let start = Instant::now();
    let pending = PendingGauge::inspect(at, request, 1, limits, &canceled).unwrap();
    let result = pending.deliver(at, request, 1, limits, &canceled).unwrap();
    let elapsed = start.elapsed();
    let stats = pending.reports.last().unwrap().stats;
    println!(
        "{label} elapsed={elapsed:?} work={} retained={} peak={} origin={:?} axes={:?} \
         start={:?} end={:?} stock={:?} air={:?} sliver={:?} reasons={:?}",
        stats.work,
        stats.bytes,
        stats.peak_bytes,
        request.chord.origin,
        request.chord.axes,
        result.from_start,
        result.from_end,
        result.remaining,
        result.air,
        result.sliver,
        result.diagnostics.map(|m| m.reason),
    );
    result
}

fn check_length(label: &str, length: Length, expected: f64) {
    let StockInterval { low, high } = length.mm;
    assert!(low.is_finite() && high.is_finite(), "{label}: {length:?}");
    assert!(
        low <= expected && expected <= high,
        "{label}: {length:?} misses analytic {expected:.12}"
    );
    assert!(
        high - low <= 0.002 && length.achieved,
        "{label}: {length:?}"
    );
}

fn check_gauge(gauge: &Gauge, gap: f64) {
    let attached = if gap == 0. { 3.2 } else { 1.6 - gap / 2. };
    for end in [&gauge.from_start, &gauge.from_end] {
        let Attachment::Anchored { length, censored } = end else {
            panic!("expected a verified anchor: {end:?}");
        };
        check_length("attachment", *length, attached);
        assert_eq!(*censored, gap == 0.);
    }
    check_length("remaining", gauge.remaining.unwrap(), 3.2 - gap);
    check_length("air", gauge.air.unwrap(), gap);
    assert_eq!(
        gauge.sliver,
        if gap == 0. {
            Sliver::Solid
        } else {
            Sliver::Clear
        }
    );
}

#[test]
fn two_sided_bore_gauge_uses_oriented_chord_and_cursor() {
    let coupon = Coupon::build(Timeline::Bore, [0.; 3], false);
    let observe = |cursor, b, reverse, label: &str| {
        let at = coupon.stock_at(cursor);
        run_gauge(&at, request(&coupon, b, reverse), label)
    };
    check_gauge(
        &observe(
            DecodedCursor::Before(coupon.approach),
            0.60,
            false,
            "before approach",
        ),
        0.,
    );
    check_gauge(
        &observe(
            DecodedCursor::Before(coupon.plunge),
            0.60,
            false,
            "after approach",
        ),
        0.,
    );
    for reverse in [false, true] {
        for (b, gap) in [(0.60, 1.60), (0.96, 0.56), (1.08, 0.)] {
            let label = format!("after bore b={b}, reversed={reverse}");
            let gauge = observe(DecodedCursor::Before(coupon.retract), b, reverse, &label);
            check_gauge(&gauge, gap);
        }
    }
    check_gauge(
        &observe(DecodedCursor::End, 0.60, false, "after retract"),
        1.60,
    );

    let at = coupon.stock_at(DecodedCursor::End);
    let mut asymmetric = request(&coupon, 0.60, false);
    asymmetric.chord.local.min[0] = -1.45;
    let unequal = run_gauge(&at, asymmetric, "asymmetric chord");
    for (end, expected) in [(&unequal.from_start, 0.65), (&unequal.from_end, 0.80)] {
        let Attachment::Anchored {
            length,
            censored: false,
        } = end
        else {
            panic!("asymmetric chord lost an anchor: {end:?}");
        };
        check_length("asymmetric attachment", *length, expected);
    }
    check_length("asymmetric remaining", unequal.remaining.unwrap(), 1.45);
    check_length("asymmetric air", unequal.air.unwrap(), 1.60);

    asymmetric.chord.local.min[0] = -0.4;
    let one_air_end = run_gauge(&at, asymmetric, "air at one anchor");
    assert!(matches!(one_air_end.from_start, Attachment::Unattached));
    let Attachment::Anchored {
        length,
        censored: false,
    } = one_air_end.from_end
    else {
        panic!("material at second anchor: {:?}", one_air_end.from_end);
    };
    check_length("single attachment", length, 0.80);
    check_length("one-anchor remaining", one_air_end.remaining.unwrap(), 0.80);
    check_length(
        "air including left endpoint",
        one_air_end.air.unwrap(),
        1.20,
    );

    let tangent = observe(DecodedCursor::End, 1., false, "tangent");
    assert_ne!(tangent.sliver, Sliver::Clear);
    assert_ne!(tangent.sliver, Sliver::Solid);
    assert!(tangent.air.is_none_or(|air| air.mm.low == 0.));
    assert_ne!(tangent.diagnostics[2].all, Some(true));
}

#[test]
fn remounted_translated_coupon_has_the_same_gauge_or_explicit_uncertainty() {
    for (offset, require_answer) in [
        ([0.; 3], true),
        ([1.0e4, -1.0e4, 1.0e4], false),
        ([1.0e8, -1.0e8, 1.0e8], false),
    ] {
        let coupon = match Coupon::try_build(Timeline::Bore, offset, true) {
            Ok(coupon) => coupon,
            Err(chipwise::Error::InvalidPart(reason)) if offset[0] == 1.0e8 => {
                println!("indexed {offset:?}: explicit part import refusal ({reason})");
                continue;
            }
            Err(unexpected) => panic!("indexed {offset:?}: {unexpected:?}"),
        };
        let at = coupon.stock_at(DecodedCursor::End);
        let gauge = run_gauge(
            &at,
            request(&coupon, 0.60, false),
            &format!("indexed {offset:?}"),
        );
        if require_answer {
            check_gauge(&gauge, 1.60);
        } else {
            for (length, expected) in [(gauge.remaining, 1.60), (gauge.air, 1.60)] {
                if let Some(Length { mm, .. }) = length {
                    assert!(mm.low <= expected && expected <= mm.high, "{mm:?}");
                }
            }
            for end in [&gauge.from_start, &gauge.from_end] {
                if let Attachment::Anchored {
                    length: Length { mm, .. },
                    censored,
                } = end
                {
                    assert!(mm.low <= 0.8 && 0.8 <= mm.high, "{end:?}");
                    if *censored {
                        assert!(mm.high >= 3.2, "censored away from chord cap: {end:?}");
                    }
                } else {
                    assert!(matches!(end, Attachment::Unknown), "{end:?}");
                }
            }
            assert!(matches!(gauge.sliver, Sliver::Clear | Sliver::Unknown));
        }
    }
}

fn inspect_point(
    at: &StockAt<'_>,
    point: StockRequest<'static>,
    generation: u64,
    canceled: &AtomicBool,
) -> StockReport<'static> {
    let limits = StockLimits::default();
    let report = at
        .inspect_stock_at(point, generation, limits, canceled)
        .unwrap();
    assert!(report.matches(at, point, generation, limits));
    assert!(!canceled.load(Ordering::Acquire));
    report
}

#[test]
fn sibling_edits_with_the_same_final_material_keep_distinct_prefix_proofs() {
    let [early, late, fresh] = Coupon::siblings();
    let point = StockRequest::point(early.work_point([0., 0., 0.125]));
    let limits = StockLimits::default();
    let canceled = AtomicBool::new(false);
    let early_cursors = [
        (DecodedCursor::Before(early.plunge), Presence::Material),
        (DecodedCursor::Through(early.plunge, 0.), Presence::Material),
        (
            DecodedCursor::Through(early.plunge, 0.5),
            Presence::Material,
        ),
        (DecodedCursor::Through(early.plunge, 0.75), Presence::Clear),
        (DecodedCursor::Through(early.plunge, 1.), Presence::Clear),
        (DecodedCursor::Before(early.retract), Presence::Clear),
        (DecodedCursor::End, Presence::Clear),
    ];
    for (cursor, expected) in early_cursors {
        let at = early.stock_at(cursor);
        let report = inspect_point(&at, point, 3, &canceled);
        assert_eq!(
            report.result.any, expected,
            "early {cursor:?}: {:?}",
            report.result
        );
    }
    let late_lateral = late.shallow.expect("late fixed-axis traversal");
    assert!(late_lateral < late.plunge);
    let late_cursors = [
        (DecodedCursor::Before(late_lateral), Presence::Material),
        (
            DecodedCursor::Through(late_lateral, 0.75),
            Presence::Material,
        ),
        (DecodedCursor::Before(late.plunge), Presence::Material),
        (DecodedCursor::Through(late.plunge, 0.75), Presence::Clear),
        (DecodedCursor::Before(late.retract), Presence::Clear),
        (DecodedCursor::End, Presence::Clear),
    ];
    for (cursor, expected) in late_cursors {
        let at = late.stock_at(cursor);
        let report = inspect_point(&at, point, 3, &canceled);
        assert_eq!(
            report.result.any, expected,
            "late {cursor:?}: {:?}",
            report.result
        );
    }

    let same_cursor = DecodedCursor::Through(early.plunge, 0.75);
    let early_at = early.stock_at(same_cursor);
    let late_at = late.stock_at(same_cursor);
    let first = inspect_point(&early_at, point, 3, &canceled);
    let sibling = inspect_point(&late_at, point, 3, &canceled);
    assert_eq!(
        (first.result.any, sibling.result.any),
        (Presence::Clear, Presence::Material)
    );
    assert!(!first.matches(&late_at, point, 3, limits));
    assert!(!sibling.matches(&early_at, point, 3, limits));
    assert!(
        !first.matches(&early_at, point, 4, limits),
        "stale after undo"
    );
    assert_eq!(fresh.plunge, early.plunge);
    let fresh_at = fresh.stock_at(same_cursor);
    let undo = inspect_point(&early_at, point, 4, &canceled);
    let independent = inspect_point(&fresh_at, point, 4, &canceled);
    assert_eq!(undo.result, independent.result);
    assert_eq!(undo.result, first.result);

    for coupon in [&early, &late] {
        let end_at = coupon.stock_at(DecodedCursor::End);
        check_gauge(
            &run_gauge(&end_at, request(coupon, 0.96, false), "sibling final"),
            0.56,
        );
    }
}

#[test]
fn zero_budget_invalid_queries_and_cancellation_publish_no_certificate() {
    let coupon = Coupon::build(Timeline::Bore, [0.; 3], false);
    let at = coupon.stock_at(DecodedCursor::End);
    let gauge = request(&coupon, 0.60, false);
    let canceled = AtomicBool::new(false);
    let defaults = StockLimits::default();
    let zero = StockLimits { work: 0, bytes: 0 };
    let pending = PendingGauge::inspect(&at, gauge, 1, zero, &canceled).unwrap();
    let exhausted = pending.deliver(&at, gauge, 1, zero, &canceled).unwrap();
    assert!(matches!(exhausted.from_start, Attachment::Unknown));
    assert!(matches!(exhausted.from_end, Attachment::Unknown));
    assert!(exhausted.remaining.is_none_or(|length| !length.achieved));
    assert!(exhausted.air.is_none_or(|length| !length.achieved));
    assert_eq!(exhausted.sliver, Sliver::Unknown);
    assert!(
        exhausted
            .diagnostics
            .iter()
            .all(|m| m.solid.is_none() && m.air.is_none())
    );
    assert_eq!(pending.reports[5].stats.work, 0);
    assert_eq!(pending.reports[5].stats.peak_bytes, 0);

    let mut invalid = gauge;
    invalid.chord.local.max[1] = 1.;
    assert!(matches!(
        PendingGauge::inspect(&at, invalid, 1, defaults, &canceled),
        Err(GaugeError::Stock(StockStop::Invalid))
    ));
    invalid = gauge;
    invalid.chord.axes[0] = invalid.chord.axes[1];
    assert!(matches!(
        PendingGauge::inspect(&at, invalid, 1, defaults, &canceled),
        Err(GaugeError::Stock(StockStop::Invalid))
    ));

    let pending = PendingGauge::inspect(&at, gauge, 1, defaults, &canceled).unwrap();
    let changed_query = request(&coupon, 0.96, false);
    assert!(matches!(
        pending.deliver(&at, changed_query, 1, defaults, &canceled),
        Err(GaugeError::Superseded)
    ));
    canceled.store(true, Ordering::Release);
    assert!(matches!(
        pending.deliver(&at, gauge, 1, defaults, &canceled),
        Err(GaugeError::Stock(StockStop::Canceled))
    ));
    assert!(matches!(
        PendingGauge::inspect(&at, gauge, 2, defaults, &canceled),
        Err(GaugeError::Stock(StockStop::Canceled))
    ));

    // Interrupt an already productive batch at a public request boundary.
    // This exercises session cancellation without timing a geometric proof.
    let interrupted = AtomicBool::new(false);
    let [start, _, sliver, ..] = gauge.queries().unwrap().requests;
    let mut session = at.inspection(2, defaults, &interrupted).unwrap();
    let first = session.inspect(start).unwrap();
    assert_eq!(first.result.any, Presence::Material);
    assert!(first.matches(&at, start, 2, defaults));
    assert!(session.stats().work > 0);
    interrupted.store(true, Ordering::Release);
    assert!(matches!(session.inspect(sliver), Err(StockStop::Canceled)));
    assert!(matches!(session.inspect(start), Err(StockStop::Canceled)));

    let canceled = AtomicBool::new(false);
    assert!(!first.matches(&at, start, 3, defaults));
    assert!(matches!(
        pending.deliver(&at, gauge, 3, defaults, &canceled),
        Err(GaugeError::Superseded)
    ));
    let retry = PendingGauge::inspect(&at, gauge, 3, defaults, &canceled).unwrap();
    let fresh = Coupon::build(Timeline::Bore, [0.; 3], false);
    let fresh_at = fresh.stock_at(DecodedCursor::End);
    let fresh_gauge = run_gauge(
        &fresh_at,
        request(&fresh, 0.60, false),
        "after independently rebuilt retry",
    );
    let delivered = retry.deliver(&at, gauge, 3, defaults, &canceled).unwrap();
    assert_eq!(delivered.diagnostics, fresh_gauge.diagnostics);
    check_gauge(&delivered, 1.60);
}

#[test]
fn repeated_inspector_alternates_stations_and_then_measures_the_span() {
    use chipwise::replay::StockInspector;

    let coupon = Coupon::build(Timeline::TwoStationBar, [0.; 3], false);
    let station = |x| StockRequest {
        source_precision_mm: Some(0.05),
        ..StockRequest::region(
            coupon.work_point([x - 0.125, -0.125, -0.125]),
            coupon.work_point([x + 0.125, 0.125, 0.125]),
        )
    };
    let left = station(-24.);
    let right = station(24.);
    let span = StockRequest {
        metric: StockMetric::Measure { width: 0.002 },
        source_precision_mm: Some(0.05),
        ..StockRequest::region(
            coupon.work_point([-26., 0., 0.]),
            coupon.work_point([26., 0., 0.]),
        )
    };
    let end = coupon.stock_at(DecodedCursor::End);
    let partial = coupon.stock_at(DecodedCursor::Through(coupon.second_station.unwrap(), 0.5));
    let active = AtomicBool::new(false);
    let limits = StockLimits::default();
    let mut inspector = StockInspector::default();
    let compare = |inspector: &mut StockInspector,
                   at: &StockAt<'_>,
                   request: StockRequest<'static>,
                   generation| {
        let warm = inspector
            .inspect(at, request, generation, limits, &active)
            .unwrap();
        let full = at
            .inspect_stock_at(request, generation, limits, &active)
            .unwrap();
        assert!(warm.matches(at, request, generation, limits));
        assert!(full.matches(at, request, generation, limits));
        assert!(!active.load(Ordering::Acquire));
        assert_eq!(warm.result.source_met, full.result.source_met);
        assert_eq!(warm.result.source_error_mm, full.result.source_error_mm);
        assert_eq!(warm.result.any, full.result.any);
        assert_eq!(warm.result.all, full.result.all);
        assert!(warm.stats.peak_bytes >= inspector.retained_bytes());
        assert!(warm.stats.peak_bytes <= limits.bytes);
        println!(
            "generation={generation} skipped={} retained={} warm work={}, full work={} status={:?}",
            inspector.skipped_moves(),
            inspector.retained_bytes(),
            warm.stats.work,
            full.stats.work,
            warm.result.any,
        );
        (warm, full)
    };

    let (cold, _) = compare(&mut inspector, &end, left, 1);
    assert_eq!(cold.result.any, Presence::Clear);
    assert_eq!(cold.result.source_met, Some(true));
    assert_eq!(inspector.skipped_moves(), 0);
    let retained = inspector.retained_bytes();
    assert!(retained > 0);

    let (prior_right, _) = compare(&mut inspector, &end, right, 2);
    assert_eq!(prior_right.result.any, Presence::Clear);
    assert_eq!(prior_right.result.source_met, Some(true));
    assert!(inspector.skipped_moves() > 0);
    assert!(!prior_right.matches(&end, left, 2, limits));

    let (revisited, _) = compare(&mut inspector, &end, left, 3);
    assert_eq!(revisited.result.any, Presence::Clear);
    assert!(inspector.skipped_moves() > 0);
    assert_ne!(inspector.retained_bytes(), 0);

    let (wide, full_wide) = compare(&mut inspector, &end, span, 4);
    for report in [wide, full_wide] {
        assert_eq!(report.result.source_met, Some(true));
        assert_eq!(report.result.units, Some(StockUnits::Mm));
        let bounds = report.result.interval.unwrap();
        assert!(bounds.low <= 48. && 48. <= bounds.high, "{bounds:?}");
        assert!(report.result.achieved && bounds.high - bounds.low <= 0.002);
    }

    let exact_source = StockRequest {
        source_precision_mm: Some(0.),
        ..right
    };
    let (precise, _) = compare(&mut inspector, &end, exact_source, 5);
    assert_eq!(precise.result.source_met, Some(false));
    assert!(!prior_right.matches(&end, exact_source, 2, limits));

    let (mid, _) = compare(&mut inspector, &partial, right, 6);
    assert_eq!(mid.result.any, Presence::Material);
    assert_eq!(mid.result.source_met, Some(true));
    assert_eq!(inspector.skipped_moves(), 0);
    assert!(!prior_right.matches(&partial, right, 2, limits));

    let (undo, _) = compare(&mut inspector, &end, right, 7);
    assert_eq!(undo.result.any, Presence::Clear);
    assert_eq!(inspector.skipped_moves(), 0);
    assert!(!prior_right.matches(&end, right, 7, limits));

    // The host also checks its token before publishing a completed report.
    let canceled = AtomicBool::new(false);
    let complete = inspector.inspect(&end, left, 8, limits, &canceled).unwrap();
    let deliverable = |report: &StockReport<'_>| {
        report.matches(&end, left, 8, limits) && !canceled.load(Ordering::Acquire)
    };
    assert!(deliverable(&complete));
    canceled.store(true, Ordering::Release);
    assert!(!deliverable(&complete));
    assert!(matches!(
        inspector.inspect(&end, right, 9, limits, &canceled),
        Err(StockStop::Canceled)
    ));

    let zero = StockLimits { bytes: 0, ..limits };
    let (poor, full_poor) = (
        inspector.inspect(&end, right, 10, zero, &active).unwrap(),
        end.inspect_stock_at(right, 10, zero, &active).unwrap(),
    );
    assert!(poor.matches(&end, right, 10, zero));
    assert_eq!(inspector.retained_bytes(), 0);
    assert_eq!(inspector.skipped_moves(), 0);
    assert_eq!(poor.stats.peak_bytes, 0);
    assert_eq!(poor.result.any, full_poor.result.any);
    assert_eq!(poor.result.any, Presence::Unknown);
    assert!(poor.result.air.is_none() && poor.result.solid.is_none());
    assert!(!poor.result.achieved);
    assert!(!poor.matches(&end, right, 10, limits));

    let (retry, _) = compare(&mut inspector, &end, right, 11);
    assert_eq!(retry.result.any, Presence::Clear);
    assert_eq!(inspector.skipped_moves(), 0);
    assert!(inspector.retained_bytes() > 0);
}
