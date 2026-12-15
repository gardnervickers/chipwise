//! Applies resolved operation heights to milling links and finished motion.
//! Hole cycles read their heights in the hole adapter instead.
//!
//! The linker stays in charge of safety: a retract height only sets the
//! minimum transfer plane, and a feed height only turns rapid descent below
//! it into fed motion. Neither can make a move lower than the linker proved.

use chipwise_camcore::link::{Between, ClearanceChoice, LinkOptions};
use chipwise_geom::{Curve3, Point3, PointIn, Unit3};
use chipwise_toolpath::{Clearance, Feed, Move, MoveKind, Span, Toolpath};

use serde_json::{Value, json};

use super::{
    frame::OperationFrame,
    spec::heights::{HeightFrame, HeightSurface, Resolved, Retraction, Slot},
};

/// Smallest piece kept when a rapid is split at the feed height, in mm.
const SPLIT_EPSILON: f64 = 1e-6;

/// Named setup and operation heights resolve to the same chart Z as
/// an authored numeric clearance. Read it before any linking retries.
pub(super) fn clearance(operation: super::PlanOperation<'_>) -> Result<Option<f64>, String> {
    use super::spec::params::CLEARANCE;
    operation
        .overrides()
        .get(CLEARANCE.key())
        .map(|value| {
            CLEARANCE
                .decode(Some(value))
                .ok_or_else(|| "Clearance Z must be finite.".into())
        })
        .transpose()
}

pub(crate) struct MillingHeights {
    resolved: Resolved,
    origin: Point3,
    axis: Point3,
    /// The operation's chart, for heights that are planes across its axis.
    frame: Option<OperationFrame>,
}

impl MillingHeights {
    pub(crate) fn new(resolved: Resolved, frame: OperationFrame) -> Self {
        Self {
            resolved,
            origin: frame
                .frame
                .apply_point(PointIn::new(Point3::ZERO))
                .into_inner(),
            axis: frame.axis.get(),
            frame: Some(frame),
        }
    }

    /// Heights that are radii about the rotary axis the operation turns
    /// the part about.
    pub(crate) fn turning(resolved: Resolved) -> Self {
        Self {
            origin: Point3::from_array(resolved.axis_point),
            axis: Point3::from_array(resolved.axis_direction),
            resolved,
            frame: None,
        }
    }

    fn level(&self, point: Point3) -> f64 {
        (point - self.origin).dot(self.axis)
    }

    /// Retract height becomes the minimum transfer plane, and full
    /// retraction sends every transfer up to it. A clearance radius about
    /// the rotary becomes the cylinder links stay outside.
    pub(crate) fn link(&self, options: &mut LinkOptions) -> Result<(), String> {
        let Some(frame) = &self.frame else {
            if let Some(radius) = self.resolved.at(Slot::Clearance) {
                if options.clearance.surface != ClearanceChoice::Auto {
                    return Err("This strategy sets its own clearance surface, so it cannot use a clearance height.".into());
                }
                let axis = Unit3::new(self.axis)
                    .ok_or("The rotary axis for the clearance height is invalid.")?;
                if !(radius.is_finite() && radius > 0.0) {
                    return Err("The clearance radius must be above the rotary axis.".into());
                }
                options.clearance.surface = ClearanceChoice::Explicit(Clearance::Cylinder {
                    point: self.origin,
                    axis,
                    radius,
                });
            }
            return Ok(());
        };
        if let Some(z) = self.resolved.at(Slot::Retract) {
            if options.clearance.surface != ClearanceChoice::Auto {
                return Err("This strategy sets its own clearance surface, so it cannot use a retract height.".into());
            }
            options.clearance.minimum_transfer_plane_point = Some(
                frame
                    .frame
                    .apply_point(PointIn::new(Point3::new(0.0, 0.0, z)))
                    .into_inner(),
            );
        }
        match self.resolved.retraction {
            Some(Retraction::Full) => options.transfers.full_retract_between_pieces = true,
            // Staying low is the user's choice over the strategy's own.
            Some(Retraction::Minimum) => {
                options.transfers.full_retract_between_pieces = false;
                options.transfers.between = Between::StayLow;
            }
            None => {}
        }
        Ok(())
    }

    /// Rapid descent below the feed height becomes fed at the plunge rate.
    pub(crate) fn feed(
        &self,
        path: &mut Toolpath,
        plunge_mm_min: f64,
        collisions: &mut [chipwise_camcore::pipeline::PathCollision],
    ) {
        if self.frame.is_none() {
            return;
        }
        let Some(feed_z) = self.resolved.at(Slot::Feed) else {
            return;
        };
        collisions.sort_by_key(|hit| (hit.span, hit.item));
        let mut hits = collisions.iter_mut().peekable();
        for (span_index, span) in path.spans.iter_mut().enumerate() {
            while hits.peek().is_some_and(|hit| hit.span < span_index) {
                hits.next();
            }
            let Span::ConstantAxis { moves, .. } = span else {
                continue;
            };
            if !moves.iter().any(|mv| mv.kind == MoveKind::Rapid) {
                continue;
            }
            let mut out = Vec::with_capacity(moves.len() + 4);
            for (item, mv) in moves.drain(..).enumerate() {
                let first = out.len();
                let split = self.split(mv, feed_z, plunge_mm_min, &mut out);
                while let Some(hit) = hits.next_if(|hit| (hit.span, hit.item) == (span_index, item))
                {
                    hit.item = first;
                    if let Some(split) = split {
                        if hit.fraction <= split {
                            hit.fraction /= split;
                        } else {
                            hit.item += 1;
                            hit.fraction = (hit.fraction - split) / (1.0 - split);
                        }
                    }
                }
            }
            *moves = out;
        }
    }

    fn split(&self, mv: Move, feed_z: f64, plunge: f64, out: &mut Vec<Move>) -> Option<f64> {
        let Curve3::Line { from, to } = mv.curve else {
            out.push(mv);
            return None;
        };
        let (start, end) = (self.level(from), self.level(to));
        // Only non-rising rapids that end below the feed height change.
        if mv.kind != MoveKind::Rapid
            || end >= feed_z - SPLIT_EPSILON
            || end > start + SPLIT_EPSILON
        {
            out.push(mv);
            return None;
        }
        let fed = |from: Point3| {
            let mut tag = mv.tag.clone();
            tag.rapid_clearance_certified = false;
            Move {
                curve: Curve3::Line { from, to },
                kind: MoveKind::Link,
                feed: Feed::PerMinute(plunge),
                tag,
            }
        };
        if start > feed_z + SPLIT_EPSILON {
            let fraction = (start - feed_z) / (start - end);
            let at = from.lerp(to, fraction);
            out.push(Move {
                curve: Curve3::Line { from, to: at },
                ..mv.clone()
            });
            out.push(fed(at));
            Some(fraction)
        } else {
            out.push(fed(from));
            None
        }
    }
}

/// Levels along the operation axis that a planned toolpath actually used,
/// so the client can show real numbers for heights left automatic.
#[derive(Default)]
struct Used {
    clearance: Option<f64>,
    retract: Option<f64>,
    feed: Option<(f64, f64)>,
    top: Option<f64>,
    bottom: Option<f64>,
}

/// Two levels closer than this are the same plane, in mm.
const SAME_LEVEL: f64 = 1e-6;

impl Used {
    fn high(slot: &mut Option<f64>, z: f64) {
        *slot = Some(slot.map_or(z, |was| was.max(z)));
    }

    fn low(slot: &mut Option<f64>, z: f64) {
        *slot = Some(slot.map_or(z, |was| was.min(z)));
    }

    fn motion(&mut self, kind: MoveKind, start: f64, end: f64) {
        match kind {
            MoveKind::Rapid => {
                Self::high(&mut self.clearance, start.max(end));
                if (start - end).abs() <= SAME_LEVEL {
                    Self::low(&mut self.retract, end);
                } else if end < start {
                    self.feed = Some(
                        self.feed
                            .map_or((end, end), |(lo, hi)| (lo.min(end), hi.max(end))),
                    );
                }
            }
            MoveKind::Cut => {
                Self::high(&mut self.top, start.max(end));
                Self::low(&mut self.bottom, start.min(end));
            }
            MoveKind::Retract => Self::high(&mut self.clearance, start.max(end)),
            kind if kind.is_cutting() => Self::low(&mut self.bottom, start.min(end)),
            _ => {}
        }
    }

    fn json(&self) -> Value {
        let round = |z: f64| (z * 1000.0).round() / 1000.0;
        let mut out = serde_json::Map::new();
        for (key, level, how) in [
            (
                "clearance",
                self.clearance,
                "highest rapid in this toolpath; moves between toolpaths can go higher",
            ),
            ("retract", self.retract, "lowest rapid transfer"),
            ("top", self.top, "highest cut"),
            ("bottom", self.bottom, "deepest cut"),
        ] {
            if let Some(z) = level {
                out.insert(key.into(), json!({"z": round(z), "how": how}));
            }
        }
        if let Some((_, hi)) = self.feed {
            // Rapids stop at many levels; the highest is the level below
            // which no motion is rapid descent.
            let feed = json!({"z": round(hi), "how": "highest level a rapid descent stops at"});
            out.insert("feed".into(), feed);
        }
        Value::Object(out)
    }
}

/// What a planned toolpath used for each height, the reference levels it
/// was measured against, and the chart they live in: along the operation's
/// own axis, or as radii from the rotary axis for an operation that turns
/// the part while it cuts. A safe cylinder or sphere the tool reaches
/// before the part turns to another orientation is reported apart from the
/// planes of a fixed-axis operation. `None` when the setup has no chart
/// for heights.
pub(crate) fn report(kind: crate::spec::OpKind, setup: &Value, path: &Toolpath) -> Option<Value> {
    let frame = HeightFrame::for_operation(kind, setup).ok()?;
    let level = |p: Point3| frame.level_of([p.x, p.y, p.z]);
    let round = |z: f64| (z * 1000.0).round() / 1000.0;
    let mut used = Used::default();
    let mut between: Option<Value> = None;
    for span in &path.spans {
        match span {
            Span::ConstantAxis { moves, .. } => {
                for mv in moves {
                    used.motion(mv.kind, level(mv.curve.start()), level(mv.curve.end()));
                }
            }
            Span::Spline { curve, kind, .. } => {
                used.motion(*kind, level(curve.start()), level(curve.end()));
            }
            Span::Simultaneous { samples, .. } => {
                for pair in samples.windows(2) {
                    used.motion(pair[1].kind, level(pair[0].tip), level(pair[1].tip));
                }
            }
            Span::Cycle { axis, holes, .. } => {
                for hole in holes {
                    let r = level(hole.top);
                    let tip = level(hole.top + axis.get() * -hole.depth);
                    Used::high(
                        &mut used.clearance,
                        level(hole.top + axis.get() * hole.retract),
                    );
                    Used::low(&mut used.retract, r);
                    Used::low(&mut used.bottom, tip);
                }
            }
            Span::Reposition { via, .. } if frame.surface == HeightSurface::Cylinder => {
                if let Clearance::Cylinder { radius, .. } = via {
                    Used::high(&mut used.clearance, *radius);
                }
            }
            Span::Reposition { via, .. } if between_orientations(via).is_some() => {
                between = between_orientations(via);
            }
            Span::Reposition { from, to, .. } => {
                Used::high(&mut used.clearance, level(from.tip).max(level(to.tip)));
            }
            Span::Event(_) => {}
        }
    }
    if frame.surface == HeightSurface::Cylinder {
        let line = &setup["rotary_line"];
        return Some(json!({
            "used": used.json(),
            "levels": {
                "stockTop": round(frame.stock_top),
                "modelTop": round(frame.model_top),
                "modelBottom": round(frame.model_bottom),
            },
            "chart": {
                "surface": "cylinder",
                "point": line["point"],
                "axis": line["direction"],
                "along": line["along"],
            },
        }));
    }
    let mut used = used.json();
    if let Some(between) = between {
        used["between"] = between;
    }
    Some(json!({
        "used": used,
        "levels": {
            "stockTop": round(frame.stock_top),
            "stockBottom": round(frame.stock_bottom),
            "modelTop": round(frame.model_top),
            "modelBottom": round(frame.model_bottom),
        },
        "chart": {
            "originModel": setup["origin_model"],
            "rotation": setup["rotation"],
            "min": [setup["stock"]["min"][0], setup["stock"]["min"][1]],
            "max": [setup["stock"]["max"][0], setup["stock"]["max"][1]],
        },
    }))
}

/// The safe surface a reposition between orientations reaches, as a
/// heights readout entry: a cylinder about the rotary the part turns
/// inside, or a sphere about the pivot. None for a plane, which is one of
/// the operation's own heights.
pub(crate) fn between_orientations(via: &Clearance) -> Option<Value> {
    let round = |z: f64| (z * 1000.0).round() / 1000.0;
    match via {
        Clearance::Plane { .. } => None,
        Clearance::Cylinder {
            point,
            axis,
            radius,
        } => Some(json!({
            "surface": "cylinder", "radius": round(*radius),
            "point": point.to_array().map(round), "axis": axis.get().to_array(),
            "how": "safe cylinder around the rotary that the part turns inside between orientations",
        })),
        Clearance::Sphere { center, radius } => Some(json!({
            "surface": "sphere", "radius": round(*radius), "center": center.to_array().map(round),
            "how": "safe sphere around the pivot that the tool turns outside between orientations",
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collision_sources_follow_moves_split_at_feed_height() {
        use chipwise_camcore::pipeline::PathCollision;
        use chipwise_geom::Rigid;
        use chipwise_toolpath::{OpId, ToolId};

        let setup = json!({
            "origin_model": [0, 0, 0], "rotation": [[1,0,0],[0,1,0],[0,0,1]],
            "stock": {"min":[-1,-1,-5], "max":[1,1,1]},
            "part_bounds": {"min":[-1,-1,-4], "max":[1,1,0]},
        });
        let overrides = json!({"heights":{"feed":{"from":"modelTop","offset":2}}});
        let levels = super::super::spec::heights::resolve_for(
            crate::engine::spec::targets::ROUGHING,
            overrides.as_object().unwrap(),
            &setup,
        )
        .unwrap()
        .unwrap();
        let frame = OperationFrame {
            frame: Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 1e-9).unwrap(),
            axis: Unit3::Z,
        };
        let heights = MillingHeights::new(levels, frame);
        let movement = |from, to, kind, feed| Move {
            curve: Curve3::Line { from, to },
            kind,
            feed,
            tag: Default::default(),
        };
        let mut path = Toolpath {
            op: OpId("rough".into()),
            tool: ToolId("mill".into()),
            tolerance: Default::default(),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![
                    movement(Point3::Z * 4., Point3::ZERO, MoveKind::Rapid, Feed::Rapid),
                    movement(
                        Point3::ZERO,
                        Point3::X,
                        MoveKind::Cut,
                        Feed::PerMinute(100.),
                    ),
                ],
            }],
        };
        // Each on its own move: down the rapid at Z 3 and Z 1, and along the cut.
        let hit = |item, fraction, at| {
            let cause = PathCollision::stock_contact(chipwise_stockview::Component::Holder);
            PathCollision::new(0, item, fraction, at, "", cause)
        };
        let mut hits = [
            hit(0, 0.25, Point3::Z * 3.),
            hit(0, 0.75, Point3::Z),
            hit(1, 0.4, Point3::X * 0.4),
        ];
        heights.feed(&mut path, 100., &mut hits);
        // Each station is still its witness on the move it now names.
        let Span::ConstantAxis { moves, .. } = &path.spans[0] else {
            unreachable!()
        };
        for hit in &hits {
            let curve = moves[hit.item].curve;
            let station = curve.point_at(curve.length() * hit.fraction);
            assert!(station.distance(hit.at) < 1e-12, "{hit:?}");
            assert_eq!(hit.finding().source.unwrap().index as usize, hit.item);
        }
        assert_eq!(
            hits.map(|h| (h.item, h.fraction)),
            [(0, 0.5), (1, 0.5), (2, 0.4)]
        );
    }

    /// Stock 2..-30 around a part 0..-25, upright or flipped about X so the
    /// tool axis is model -Z and the chart origin is on the model's underside.
    fn setup(flipped: bool) -> (Value, OperationFrame) {
        use chipwise_geom::Rigid;
        let upright = json!({
            "origin_model": [0.0, 0.0, 0.0],
            "rotation": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            "stock": {"min": [-50.0, -50.0, -30.0], "max": [50.0, 50.0, 2.0]},
            "part_bounds": {"min": [-45.0, -45.0, -25.0], "max": [45.0, 45.0, 0.0]},
        });
        if !flipped {
            let frame = Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 1e-9).unwrap();
            return (
                upright,
                OperationFrame {
                    frame,
                    axis: Unit3::Z,
                },
            );
        }
        let down = |axis: Point3| Unit3::new(-axis).unwrap();
        let frame = Rigid::from_axes(Point3::Z * -25.0, Unit3::X, down(Point3::Y), 1e-9).unwrap();
        (
            json!({
                "origin_model": [0.0, 0.0, -25.0],
                "rotation": [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]],
                "stock": {"min": [-50.0, -50.0, -27.0], "max": [50.0, 50.0, 5.0]},
                "part_bounds": upright["part_bounds"],
            }),
            OperationFrame {
                frame,
                axis: down(Point3::Z),
            },
        )
    }

    fn milling(flipped: bool, heights: Value) -> MillingHeights {
        let (setup, frame) = setup(flipped);
        let overrides = json!({ "heights": heights });
        let resolved = super::super::spec::heights::resolve_for(
            crate::engine::spec::targets::ROUGHING,
            overrides.as_object().unwrap(),
            &setup,
        )
        .unwrap()
        .unwrap();
        MillingHeights::new(resolved, frame)
    }

    fn line(from: Point3, to: Point3, kind: MoveKind) -> Move {
        Move {
            curve: Curve3::Line { from, to },
            kind,
            feed: if kind == MoveKind::Rapid {
                Feed::Rapid
            } else {
                Feed::PerMinute(300.)
            },
            tag: Default::default(),
        }
    }

    fn path(axis: Unit3, moves: Vec<Move>) -> Toolpath {
        use chipwise_toolpath::{OpId, ToolId};
        Toolpath {
            op: OpId("rough".into()),
            tool: ToolId("mill".into()),
            tolerance: Default::default(),
            spans: vec![Span::ConstantAxis { axis, moves }],
        }
    }

    /// The retract height is a plane across each setup's own tool axis, so
    /// after a flip it lies on the other side of the part in model Z.
    #[test]
    fn retract_height_is_the_transfer_plane_along_the_setups_own_axis() {
        let heights = json!({"retract": {"from": "stockTop", "offset": 4}, "retraction": "full"});
        for (flipped, plane) in [(false, Point3::Z * 6.0), (true, Point3::Z * -34.0)] {
            let mut options = LinkOptions::default();
            assert!(!options.transfers.full_retract_between_pieces);
            milling(flipped, heights.clone())
                .link(&mut options)
                .unwrap();
            let at = options.clearance.minimum_transfer_plane_point.unwrap();
            assert!((at - plane).length() < 1e-9, "flipped {flipped}: {at:?}");
            assert!(options.transfers.full_retract_between_pieces);
        }
        // Without full retraction the linker keeps its own choice of transfers.
        let mut options = LinkOptions::default();
        milling(false, json!({"retract": {"from": "stockTop", "offset": 4}}))
            .link(&mut options)
            .unwrap();
        assert!(!options.transfers.full_retract_between_pieces);
        assert_eq!(options.transfers.between, Between::Quickest);
        // Staying low overrides a strategy that retracts between pieces.
        let mut options = LinkOptions {
            transfers: chipwise_camcore::link::TransferOptions {
                full_retract_between_pieces: true,
                ..Default::default()
            },
            ..Default::default()
        };
        milling(false, json!({"retraction": "minimum"}))
            .link(&mut options)
            .unwrap();
        assert!(!options.transfers.full_retract_between_pieces);
        assert_eq!(options.transfers.between, Between::StayLow);
        // A strategy with its own clearance surface cannot take one.
        let mut own = LinkOptions {
            clearance: chipwise_camcore::link::ClearanceOptions {
                surface: ClearanceChoice::Explicit(Clearance::Plane {
                    point: Point3::Z * 30.0,
                    normal: Unit3::Z,
                }),
                ..Default::default()
            },
            ..Default::default()
        };
        let refused = milling(false, heights).link(&mut own).unwrap_err();
        assert!(refused.contains("cannot use a retract height"), "{refused}");
    }

    /// Below the feed height the tool only feeds down and only rapids up.
    #[test]
    fn rapid_descent_below_the_feed_height_is_fed_at_the_plunge_rate() {
        // Feed height 2 mm above the stock top, in each setup's own chart.
        let heights = json!({"feed": {"from": "stockTop", "offset": 2}});
        for (flipped, feed_z) in [(false, 4.0), (true, 7.0)] {
            let milling = milling(flipped, heights.clone());
            let frame = milling.frame.unwrap();
            let at = |x: f64, level: f64| {
                frame
                    .frame
                    .apply_point(PointIn::new(Point3::new(x, 0.0, level)))
                    .into_inner()
            };
            let mut path = path(
                frame.axis,
                vec![
                    line(at(0., 20.), at(0., -3.), MoveKind::Rapid),
                    line(at(0., -3.), at(5., -3.), MoveKind::Cut),
                    line(at(5., -3.), at(5., 20.), MoveKind::Rapid),
                    line(at(5., 20.), at(9., 20.), MoveKind::Rapid),
                    line(at(9., 20.), at(9., feed_z), MoveKind::Rapid),
                    line(at(9., feed_z), at(9., -1.), MoveKind::Rapid),
                ],
            );
            milling.feed(&mut path, 120., &mut []);
            let Span::ConstantAxis { moves, .. } = &path.spans[0] else {
                unreachable!()
            };
            let seen: Vec<_> = moves
                .iter()
                .map(|mv| {
                    let level = |p: Point3| (milling.level(p) * 1e9).round() / 1e9;
                    (mv.kind, level(mv.curve.start()), level(mv.curve.end()))
                })
                .collect();
            assert_eq!(
                seen,
                [
                    (MoveKind::Rapid, 20., feed_z),
                    (MoveKind::Link, feed_z, -3.),
                    (MoveKind::Cut, -3., -3.),
                    (MoveKind::Rapid, -3., 20.),
                    (MoveKind::Rapid, 20., 20.),
                    (MoveKind::Rapid, 20., feed_z),
                    (MoveKind::Link, feed_z, -1.),
                ],
                "flipped {flipped}"
            );
            for mv in moves.iter().filter(|mv| mv.kind == MoveKind::Link) {
                assert_eq!(mv.feed, Feed::PerMinute(120.));
                assert!(!mv.tag.rapid_clearance_certified);
            }
        }
    }

    /// The readout measures what the path used along the setup's own axis
    /// and names the chart those levels are in.
    #[test]
    fn a_flipped_setups_report_is_in_its_own_chart() {
        let (setup, frame) = setup(true);
        let at = |x: f64, level: f64| {
            frame
                .frame
                .apply_point(PointIn::new(Point3::new(x, 0.0, level)))
                .into_inner()
        };
        // Model Z runs the other way: level 9 above the flipped part is Z-34.
        assert!((at(0., 9.) - Point3::Z * -34.0).length() < 1e-9);
        let path = path(
            frame.axis,
            vec![
                line(at(0., 9.), at(4., 9.), MoveKind::Rapid),
                line(at(4., 9.), at(4., 1.), MoveKind::Rapid),
                line(at(4., 1.), at(4., -4.), MoveKind::Plunge),
                line(at(4., -4.), at(8., -4.), MoveKind::Cut),
                line(at(8., -4.), at(8., 25.), MoveKind::Retract),
            ],
        );
        let report = report(crate::engine::spec::targets::ROUGHING, &setup, &path).unwrap();
        let used = |height: &str| report["used"][height]["z"].as_f64();
        assert_eq!(used("clearance"), Some(25.));
        assert_eq!(used("retract"), Some(9.));
        assert_eq!(used("feed"), Some(1.));
        assert_eq!(used("top"), Some(-4.));
        assert_eq!(used("bottom"), Some(-4.));
        assert_eq!(
            report["levels"],
            json!({"stockTop": 5.0, "stockBottom": -27.0, "modelTop": 0.0, "modelBottom": -25.0})
        );
        assert_eq!(report["chart"]["originModel"], setup["origin_model"]);
        assert_eq!(report["chart"]["rotation"], setup["rotation"]);
        assert_eq!(report["chart"]["min"], json!([-50.0, -50.0]));
        assert_eq!(report["chart"]["max"], json!([50.0, 50.0]));
    }

    #[test]
    fn used_levels_come_from_the_motion() {
        let mut used = Used::default();
        // Up to clearance, across at the transfer plane, rapid down, then cut.
        used.motion(MoveKind::Rapid, 2.0, 17.0);
        used.motion(MoveKind::Rapid, 6.0, 6.0);
        used.motion(MoveKind::Rapid, 6.0, 4.0);
        used.motion(MoveKind::Rapid, 6.0, 2.5);
        used.motion(MoveKind::Plunge, 4.0, -3.0);
        used.motion(MoveKind::Cut, -3.0, -3.0);
        used.motion(MoveKind::Ramp, -3.0, -18.0);
        used.motion(MoveKind::Link, -18.0, -18.0);
        assert_eq!(
            used.json(),
            json!({
                "clearance": {"z": 17.0, "how": "highest rapid in this toolpath; moves between toolpaths can go higher"},
                "retract": {"z": 6.0, "how": "lowest rapid transfer"},
                "feed": {"z": 4.0, "how": "highest level a rapid descent stops at"},
                "top": {"z": -3.0, "how": "highest cut"},
                "bottom": {"z": -18.0, "how": "deepest cut"},
            })
        );
        assert_eq!(Used::default().json(), json!({}));
    }
}
