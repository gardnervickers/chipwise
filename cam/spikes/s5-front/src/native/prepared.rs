//! Preserve the spike's certified connectors at the prepared native boundary.

use chipwise_cam::engine::OperationFrame;
use chipwise_camcore::link::{PreparedIntent, PreparedLeg, PreparedSource, PreparedStream};
use chipwise_geom::{Point3, PointIn, Unit3};
use chipwise_toolpath::{Feed, MoveKind as Kind, OpId, ToolId};

use crate::{
    certification::uses_entry_feed,
    clearance::{ClearedColumns, PostedModel},
    plan::{Certified, lifted_path, path_seconds},
    section::{MoveKind, PathPoint},
};

pub(super) struct Schedule {
    pub(super) stream: PreparedStream,
    tail: Option<(PathPoint, PreparedSource)>,
}

impl Schedule {
    pub(super) fn new(op: OpId, tool: ToolId, axis: Unit3) -> Self {
        Self {
            stream: PreparedStream {
                op,
                tool,
                axis,
                legs: Vec::new(),
            },
            tail: None,
        }
    }

    pub(super) fn bridge(
        &mut self,
        level: usize,
        pass: usize,
        anchor: Option<PathPoint>,
        frame: &OperationFrame,
        stock: &ClearedColumns,
        clearance: f64,
        rapid_floor: f64,
    ) -> Result<(), String> {
        let (Some((from, _)), Some(to)) = (self.tail, anchor) else {
            return Ok(());
        };
        if !stock.clear_posted_axial(from.xy(), from.z_chart_depth)
            || !stock.clear_posted_axial(to.xy(), to.z_chart_depth)
        {
            return Err(format!(
                "Prepared interlevel connector has no clear axial column at level {level}"
            ));
        }
        let high = (stock.model.blank_max[2] + clearance)
            .max(from.z_chart_depth)
            .max(to.z_chart_depth);
        let mut transfer = lifted_path(from, to, stock, high, rapid_floor, [to.xy()]);
        if rapid_floor > high && from.xy() != to.xy() {
            let full = lifted_path(from, to, stock, rapid_floor, rapid_floor, [to.xy()]);
            if path_seconds(from, &full, stock) < path_seconds(from, &transfer, stock) {
                transfer = full;
            }
        }
        let mut previous = from;
        for (j, point) in transfer.into_iter().enumerate() {
            self.push(
                previous,
                point,
                frame,
                stock.model,
                PreparedSource {
                    level: id(level)?,
                    pass: id(pass)?,
                    chord: id(j)?,
                },
            );
            previous = point;
        }
        Ok(())
    }

    pub(super) fn append(
        &mut self,
        level: usize,
        first_pass: usize,
        certified: &Certified,
        frame: &OperationFrame,
        model: PostedModel,
    ) -> Result<(), String> {
        let mut pass = first_pass;
        let mut ends = certified.pass_ends.iter().copied().peekable();
        for (j, pair) in certified.path.windows(2).enumerate() {
            let chord = j + 1;
            if ends.peek().is_some_and(|&end| end < chord) {
                ends.next();
                pass += 1;
            }
            self.push(
                pair[0],
                pair[1],
                frame,
                model,
                PreparedSource {
                    level: id(level)?,
                    pass: id(pass)?,
                    chord: id(chord + 3)?,
                },
            );
        }
        if let Some(&tail) = certified.path.last() {
            self.tail = Some((
                tail,
                PreparedSource {
                    level: id(level)?,
                    pass: id(pass)?,
                    chord: u32::MAX,
                },
            ));
        }
        Ok(())
    }

    pub(super) fn retract(
        &mut self,
        frame: &OperationFrame,
        stock: &ClearedColumns,
        clearance: f64,
    ) -> Result<(), String> {
        let Some((from, source)) = self.tail else {
            return Ok(());
        };
        let top = stock.model.blank_max[2] + clearance;
        if from.z_chart_depth >= top {
            return Ok(());
        }
        if !stock.clear_posted_axial(from.xy(), from.z_chart_depth) {
            return Err("Prepared terminal retract has no clear axial column".into());
        }
        self.push(
            from,
            PathPoint {
                kind: MoveKind::Retract,
                z_chart_depth: top,
                ..from
            },
            frame,
            stock.model,
            source,
        );
        Ok(())
    }

    fn push(
        &mut self,
        from: PathPoint,
        to: PathPoint,
        frame: &OperationFrame,
        model: PostedModel,
        source: PreparedSource,
    ) {
        let position = |p: PathPoint| {
            frame
                .frame
                .apply_point(PointIn::new(Point3::new(p.x, p.y, p.z_chart_depth)))
                .into_inner()
        };
        let (a, b) = (position(from), position(to));
        if a == b {
            return;
        }
        let cut_feed = Feed::PerMinute(model.cut_feed_mm_min);
        let entry_feed = Feed::PerMinute(model.entry_feed_mm_min);
        let (kind, feed, intent) = match to.kind {
            MoveKind::Rapid => (Kind::Rapid, Feed::Rapid, PreparedIntent::Travel),
            MoveKind::Retract => (Kind::Retract, cut_feed, PreparedIntent::Travel),
            MoveKind::Link if uses_entry_feed(from, to) => {
                (Kind::Plunge, entry_feed, PreparedIntent::Travel)
            }
            MoveKind::Link => (Kind::Link, cut_feed, PreparedIntent::Travel),
            MoveKind::Cut | MoveKind::WallContour => (Kind::Cut, cut_feed, PreparedIntent::Remove),
            MoveKind::Lead => (Kind::Lead, cut_feed, PreparedIntent::Remove),
            MoveKind::Plunge => (Kind::Plunge, entry_feed, PreparedIntent::Remove),
            MoveKind::Ramp => (Kind::Ramp, entry_feed, PreparedIntent::Remove),
        };
        self.stream.legs.push(PreparedLeg {
            from: a,
            to: b,
            kind,
            feed,
            intent,
            source,
        });
    }
}

fn id(value: usize) -> Result<u32, String> {
    u32::try_from(value).map_err(|_| "Prepared motion source index overflow".into())
}
