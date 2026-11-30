//! Import the legacy camlib stream into part-frame millimetres.

mod cycle;

use std::{error::Error, f64::consts::TAU, fmt};

use camlib::motion::{self as legacy, Event, Motion, WorkFrame};
use serde::{Deserialize, Serialize};

use crate::{
    CompensationSide, CoolantMode, Feed, HoleCycle, HoleTarget, MachineEvent, Move, MoveKind,
    MoveTag, OpId, Span, SpindleDirection, ToolId, Toolpath, ValidateOptions, ValidationError,
    geometry::{Curve3, Point3, Unit3, Vec3},
};

/// A camlib import failed. Event indices refer to the original stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ConvertError {
    /// The work-to-part transform is invalid.
    InvalidFrame {
        /// The frame problem.
        message: String,
    },
    /// A valid camlib feature has no canonical representation in this importer.
    Unsupported {
        /// Zero-based source event index.
        event_index: usize,
        /// The unsupported feature.
        what: String,
    },
    /// An event or its surrounding source events are inconsistent.
    InvalidEvent {
        /// Zero-based source event index.
        event_index: usize,
        /// The source event problem.
        message: String,
    },
    /// The resulting part-frame operation failed canonical validation.
    InvalidToolpath {
        /// Zero-based index of the first motion or cycle in the operation run.
        event_index: usize,
        /// Identifier of the offending operation.
        op: OpId,
        /// Validation problems in canonical span order.
        errors: Vec<ValidationError>,
    },
}

impl fmt::Display for ConvertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFrame { message } => write!(f, "Invalid camlib work frame. {message}"),
            Self::Unsupported { event_index, what } => {
                write!(f, "Camlib event {event_index} uses unsupported {what}.")
            }
            Self::InvalidEvent {
                event_index,
                message,
            } => write!(f, "Invalid camlib event {event_index}. {message}"),
            Self::InvalidToolpath {
                event_index,
                op,
                errors,
            } => {
                write!(
                    f,
                    "Operation {} at camlib event {event_index} is invalid.",
                    op.0
                )?;
                for error in errors {
                    write!(f, " {error}")?;
                }
                Ok(())
            }
        }
    }
}

impl Error for ConvertError {}

fn invalid(event_index: usize, message: impl Into<String>) -> ConvertError {
    ConvertError::InvalidEvent {
        event_index,
        message: message.into(),
    }
}

fn unsupported(event_index: usize, what: &str) -> ConvertError {
    ConvertError::Unsupported {
        event_index,
        what: what.into(),
    }
}

/// Converts one camlib setup into canonical toolpaths in stream order.
///
/// Camlib's frame columns express work X/Y/Z in part coordinates. Its
/// `to_design` maps positions into the part frame and its +Z points from tip
/// to spindle. Work offset selection belongs to the setup and is omitted
/// because the supplied frame already states the coordinate transform.
/// Tolerance use starts at zero because camlib does not report measurements.
/// Cutter compensation supplies left/right/off intent to move tags, whose
/// orientation reference is the tool axis.
///
/// Machine events before or between runs attach to the following run. The
/// last run keeps trailing events. A tool-change tip reference reset is
/// supplied by the first motion of the new run. The output is checked with
/// the default canonical validation options.
pub fn from_camlib(events: &[Event], frame: &WorkFrame) -> Result<Vec<Toolpath>, ConvertError> {
    frame
        .validate()
        .map_err(|message| ConvertError::InvalidFrame { message })?;
    let Some(axis) = Unit3::from_unit(Vec3::from_array(frame.z)) else {
        return Err(ConvertError::InvalidFrame {
            message: "Work +Z must be a unit direction in the part frame.".into(),
        });
    };

    let mut importer = Importer {
        frame,
        axis,
        options: ValidateOptions::default(),
        output: Vec::new(),
        run: None,
        pending: Vec::new(),
        spindle: None,
        feed_per_rev: None,
        compensation: CompensationSide::Off,
    };
    let mut index = 0;
    while let Some(event) = events.get(index) {
        let advance = importer.consume(index, event, &events[index + 1..])?;
        index += 1 + advance;
    }
    importer.finish()
}

struct Importer<'a> {
    frame: &'a WorkFrame,
    axis: Unit3,
    options: ValidateOptions,
    output: Vec<Toolpath>,
    run: Option<Run>,
    pending: Vec<(usize, MachineEvent)>,
    spindle: Option<(f64, legacy::SpindleDirection)>,
    feed_per_rev: Option<f64>,
    compensation: CompensationSide,
}

impl Importer<'_> {
    fn consume(
        &mut self,
        index: usize,
        event: &Event,
        following: &[Event],
    ) -> Result<usize, ConvertError> {
        let control = match event {
            Event::Motion { motion } if motion.kind == legacy::MoveKind::Tap => {
                let (cycle, hole) = cycle::tap(self, index, motion, following.first())?;
                let axis = self.axis;
                let run = self.begin(index, motion)?;
                run.push_cycle(axis, cycle, hole, false);
                return Ok(1);
            }
            Event::Motion { motion } => {
                self.push_move(index, motion)?;
                return Ok(0);
            }
            Event::Cycle { covers, .. } => {
                let count = *covers as usize;
                let covered = following.get(..count).ok_or_else(|| {
                    invalid(index, "Canned cycle coverage exceeds the event stream.")
                })?;
                self.push_canned_cycle(index, event, covered)?;
                return Ok(count);
            }
            Event::ToolChange {
                tool,
                number,
                length_register,
                ..
            } => MachineEvent::ToolChange {
                tool: ToolId(tool.clone()),
                number: *number,
                length_register: *length_register,
            },
            Event::Spindle { rpm, direction } => {
                if !rpm.is_finite() || *rpm < 0.0 {
                    return Err(invalid(
                        index,
                        "Spindle speed must be finite and non-negative.",
                    ));
                }
                if *rpm == 0.0 {
                    self.spindle = None;
                    MachineEvent::SpindleStop
                } else {
                    self.spindle = Some((*rpm, *direction));
                    MachineEvent::Spindle {
                        rpm: *rpm,
                        direction: match direction {
                            legacy::SpindleDirection::Cw => SpindleDirection::Cw,
                            legacy::SpindleDirection::Ccw => SpindleDirection::Ccw,
                        },
                    }
                }
            }
            Event::Coolant { mode } => MachineEvent::Coolant(match mode {
                legacy::Coolant::Off => CoolantMode::Off,
                legacy::Coolant::Flood => CoolantMode::Flood,
                legacy::Coolant::Mist => CoolantMode::Mist,
            }),
            Event::Dwell { seconds } => MachineEvent::Dwell { seconds: *seconds },
            Event::Stop { optional } => MachineEvent::Stop {
                optional: *optional,
            },
            Event::WorkOffset { .. } => return Ok(0),
            Event::FeedPerRev { mm_rev } => {
                if !mm_rev.is_finite() || *mm_rev < 0.0 {
                    return Err(invalid(
                        index,
                        "Feed per revolution must be finite and non-negative.",
                    ));
                }
                self.feed_per_rev = (*mm_rev > 0.0).then_some(*mm_rev);
                return Ok(0);
            }
            Event::CutterCompensation { side, .. } => {
                self.compensation = match side {
                    legacy::CompensationSide::Off => CompensationSide::Off,
                    legacy::CompensationSide::Left => CompensationSide::Left,
                    legacy::CompensationSide::Right => CompensationSide::Right,
                };
                return Ok(0);
            }
            Event::SpindleOrient { .. } => {
                return Err(unsupported(
                    index,
                    "spindle orientation outside a fine bore",
                ));
            }
            Event::Beam { .. } => return Err(unsupported(index, "beam control")),
            Event::HeightControl { .. } => return Err(unsupported(index, "height control")),
            Event::SurfaceSpeed { .. } => return Err(unsupported(index, "constant surface speed")),
        };
        self.pending.push((index, control));
        Ok(0)
    }

    fn begin(&mut self, index: usize, motion: &Motion) -> Result<&mut Run, ConvertError> {
        let new_run = self
            .run
            .as_ref()
            .is_none_or(|run| run.path.op.0 != motion.operation);
        if new_run {
            self.close_run()?;
        }
        let run = self.run.get_or_insert_with(|| Run {
            index,
            path: Toolpath {
                op: OpId(motion.operation.clone()),
                tool: ToolId(motion.tool.clone()),
                spans: Vec::new(),
                tolerance: Default::default(),
            },
        });
        if run.path.tool.0 != motion.tool {
            return Err(invalid(index, "One operation run must use one tool."));
        }
        run.attach(std::mem::take(&mut self.pending))?;
        Ok(run)
    }

    fn close_run(&mut self) -> Result<(), ConvertError> {
        if let Some(run) = self.run.take() {
            run.path
                .validate(&self.options)
                .map_err(|errors| ConvertError::InvalidToolpath {
                    event_index: run.index,
                    op: run.path.op.clone(),
                    errors,
                })?;
            self.output.push(run.path);
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Vec<Toolpath>, ConvertError> {
        if let Some(run) = &mut self.run {
            run.attach(std::mem::take(&mut self.pending))?;
        } else if let Some((index, _)) = self.pending.first() {
            return Err(invalid(
                *index,
                "Machine events need a motion to identify their operation and tool.",
            ));
        }
        self.close_run()?;
        Ok(self.output)
    }

    fn point(&self, point: legacy::Vec3) -> Point3 {
        Point3::from_array(self.frame.to_design(point))
    }

    fn push_move(&mut self, index: usize, motion: &Motion) -> Result<(), ConvertError> {
        let kind = match motion.kind {
            legacy::MoveKind::Rapid => MoveKind::Rapid,
            legacy::MoveKind::Cut => MoveKind::Cut,
            legacy::MoveKind::Plunge => MoveKind::Plunge,
            legacy::MoveKind::Lead => MoveKind::Lead,
            legacy::MoveKind::Link => MoveKind::Link,
            legacy::MoveKind::Retract => MoveKind::Retract,
            legacy::MoveKind::Tap => return Err(invalid(index, "Unexpected tapping motion.")),
            legacy::MoveKind::Shift => return Err(unsupported(index, "shift outside a fine bore")),
            legacy::MoveKind::Thread => return Err(unsupported(index, "threading motion")),
        };
        if motion
            .feed_mm_min
            .is_some_and(|feed| !feed.is_finite() || feed <= 0.0)
        {
            return Err(invalid(
                index,
                "Programmed feed must be finite and positive.",
            ));
        }
        let (curve, full_turns) = self.curve(index, &motion.curve)?;
        let feed = self.feed(motion.feed_mm_min, kind.is_cutting());
        let axis = self.axis;
        let tag = MoveTag {
            compensation: self.compensation,
            ..MoveTag::default()
        };
        let movement = Move {
            curve,
            kind,
            feed,
            tag,
        };
        let run = self.begin(index, motion)?;
        if let Curve3::Arc {
            from,
            center,
            normal,
            ..
        } = movement.curve
        {
            for _ in 0..full_turns {
                run.push_move(
                    axis,
                    Move {
                        curve: Curve3::Arc {
                            from,
                            to: from,
                            center,
                            normal,
                        },
                        ..movement.clone()
                    },
                );
            }
        }
        run.push_move(axis, movement);
        Ok(())
    }

    fn feed(&self, feed_mm_min: Option<f64>, cutting: bool) -> Feed {
        match (feed_mm_min, self.feed_per_rev, cutting) {
            (None, _, _) => Feed::Rapid,
            (Some(_), Some(value), true) => Feed::PerRevolution(value),
            (Some(value), _, _) => Feed::PerMinute(value),
        }
    }

    fn curve(&self, index: usize, source: &legacy::Curve) -> Result<(Curve3, u32), ConvertError> {
        let tol = self.options.continuity;
        source
            .prepare(tol)
            .map_err(|message| invalid(index, message))?;
        let from = self.point(source.start());
        let to = self.point(source.end());
        let (center, plane, sweep) = match *source {
            legacy::Curve::Line { .. } => return Ok((Curve3::Line { from, to }, 0)),
            legacy::Curve::Arc {
                center,
                plane,
                sweep_rad,
                ..
            }
            | legacy::Curve::Helix {
                center,
                plane,
                sweep_rad,
                ..
            } => (center, plane, sweep_rad),
        };
        let [u, v, w] = plane.axes();
        let start = source.start();
        let radius = (start[u] - center[u]).hypot(start[v] - center[v]);
        let basis = [self.frame.x, self.frame.y, self.frame.z];
        let Some(normal) = Unit3::from_unit(Vec3::from_array(basis[w]) * sweep.signum()) else {
            return Err(invalid(index, "Circular motion needs a unit plane normal."));
        };
        let center = self.point(center);
        let sweep = sweep.abs();
        let (curve, extra_arcs, expected) = if matches!(source, legacy::Curve::Helix { .. }) {
            let base = Curve3::Helix {
                from,
                to,
                center,
                normal,
                turns: 0,
            };
            let planar_sweep = base.sweep().unwrap_or(f64::NAN);
            let turns = ((sweep - planar_sweep) / TAU).round().max(0.0) as u32;
            (
                Curve3::Helix {
                    from,
                    to,
                    center,
                    normal,
                    turns,
                },
                0,
                sweep,
            )
        } else {
            // Camlib also permits planar arcs that wind more than once.
            // Split whole revolutions into exact full circles in that case.
            let turns = sweep / TAU;
            let nearest_turn = turns.round() as u32;
            if nearest_turn > 0
                && (sweep - f64::from(nearest_turn) * TAU).abs() * radius <= tol
                && from.distance(to) <= tol
            {
                (
                    Curve3::Arc {
                        from,
                        to: from,
                        center,
                        normal,
                    },
                    nearest_turn - 1,
                    TAU,
                )
            } else {
                let whole = turns.floor() as u32;
                let remainder = sweep - f64::from(whole) * TAU;
                (
                    Curve3::Arc {
                        from,
                        to,
                        center,
                        normal,
                    },
                    whole,
                    remainder,
                )
            }
        };
        if !curve
            .sweep()
            .is_some_and(|converted| (converted - expected).abs() * radius <= tol)
        {
            return Err(invalid(
                index,
                "Circular endpoints cannot represent the signed camlib sweep within the default continuity tolerance.",
            ));
        }
        Ok((curve, extra_arcs))
    }
}

struct Run {
    index: usize,
    path: Toolpath,
}

impl Run {
    fn attach(&mut self, events: Vec<(usize, MachineEvent)>) -> Result<(), ConvertError> {
        for (index, event) in events {
            if let MachineEvent::ToolChange { tool, .. } = &event
                && *tool != self.path.tool
            {
                return Err(invalid(
                    index,
                    "Tool change does not match the operation's motion tool.",
                ));
            }
            self.path.spans.push(Span::Event(event));
        }
        Ok(())
    }

    fn push_move(&mut self, axis: Unit3, movement: Move) {
        if let Some(Span::ConstantAxis { moves, .. }) = self.path.spans.last_mut() {
            moves.push(movement);
        } else {
            self.path.spans.push(Span::ConstantAxis {
                axis,
                moves: vec![movement],
            });
        }
    }

    fn push_cycle(&mut self, axis: Unit3, cycle: HoleCycle, hole: HoleTarget, merge: bool) {
        if merge && let Some(Span::Cycle { holes, .. }) = self.path.spans.last_mut() {
            holes.push(hole);
        } else {
            self.path.spans.push(Span::Cycle {
                axis,
                cycle,
                holes: vec![hole],
            });
        }
    }
}

#[cfg(test)]
mod tests;
