//! Incremental section stock and angular certificate for tentative chords.

use std::{collections::VecDeque, rc::Rc, sync::OnceLock};

use crate::section::{Level, MoveKind, PathPoint, Point, bounds};

use super::{
    ARC_INSET_FRACTION, EngagementAngles, Frame, engagement_angles, engagement_degrees,
    forward_engagement,
    grid::{CELLS_PER_RADIUS, Lattice, Mask},
    motion::{EPS, Motion, cutting},
    refined_engagement_deg, sample_count, verification_angle,
};

#[derive(Clone, Default)]
struct Pending {
    travelled: f64,
    discs: VecDeque<(f64, Point)>,
}

impl Pending {
    fn stamp(&mut self, point: Point, radius: f64, mut age: impl FnMut(Point)) {
        if let Some(&(_, last)) = self.discs.back() {
            let distance = (point[0] - last[0]).hypot(point[1] - last[1]);
            if distance <= EPS {
                return;
            }
            self.travelled += distance;
        }
        self.discs.push_back((self.travelled, point));
        while let Some(&(at, point)) = self.discs.front() {
            if self.travelled - at <= radius / 4.0 {
                break;
            }
            self.discs.pop_front();
            age(point);
        }
    }

    fn intersects(&self, p: Point, radius: f64) -> bool {
        let radius_squared = radius * radius;
        self.discs.iter().rev().any(|(_, at)| {
            let dx = p[0] - at[0];
            let dy = p[1] - at[1];
            dx * dx + dy * dy <= radius_squared
        })
    }
}

/// Keep recent sweeps analytic for angular probes. The residue replay
/// continues to stamp every disc immediately in its own mask.
#[derive(Clone)]
pub(super) struct RecentSweeps {
    committed: Rc<Mask>,
    radius: f64,
    pending: Pending,
}

impl RecentSweeps {
    pub(super) fn new(original: &Mask, radius: f64) -> Self {
        Self {
            committed: Rc::new(original.clone()),
            radius,
            pending: Pending::default(),
        }
    }

    pub(super) fn stamp(&mut self, point: Point) {
        let committed = &mut self.committed;
        self.pending.stamp(point, self.radius, |p| {
            Rc::make_mut(committed).stamp(p, self.radius);
        });
    }

    pub(super) fn occupied(&self, p: Point) -> bool {
        self.committed.occupied(p) && !self.pending.intersects(p, self.radius)
    }
}

/// A proposed chord shares committed stock and carries only the pending
/// discs and the few stamps that would age while probing it.
struct Probe<'a> {
    recent: &'a RecentSweeps,
    pending: Pending,
    aged: Vec<Point>,
}

impl<'a> Probe<'a> {
    fn new(recent: &'a RecentSweeps) -> Self {
        Self {
            pending: recent.pending.clone(),
            aged: Vec::new(),
            recent,
        }
    }

    fn stamp(&mut self, point: Point) {
        self.pending
            .stamp(point, self.recent.radius, |p| self.aged.push(p));
    }

    fn occupied(&self, p: Point) -> bool {
        let radius = self.recent.radius;
        self.recent.committed.occupied(p)
            && !self.pending.intersects(p, radius)
            && !self
                .aged
                .iter()
                .any(|&at| self.recent.committed.disc_contains_cell(at, radius, p))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AngularRefusal {
    Sampling,
    Direction {
        at: Point,
        right_deg: f64,
        left_deg: f64,
    },
    Load {
        at: Point,
        binned_deg: f64,
        measured_deg: f64,
        limit_deg: f64,
    },
}

/// Section load on the same seam-attached frame used by the path verifier.
/// Keep the accepted prefix synchronized using world-space emitted chords.
#[derive(Clone)]
pub(crate) struct AngularReplay {
    frame: Frame,
    recent: RecentSweeps,
    pitch: f64,
    aim: f64,
    world_depth: f64,
}

impl AngularReplay {
    #[cfg(test)]
    pub(crate) fn new(level: &Level, path: &[PathPoint]) -> Result<Self, String> {
        Self::with_frame(level, Frame::new(level, path)?)
    }

    pub(crate) fn with_frame(level: &Level, frame: Frame) -> Result<Self, String> {
        let world_depth = level.depth;
        let (level, _) = frame.inputs(level, &[])?;
        let radius = level.tool_radius;
        let section = &level.section;
        let (low, high) = bounds(&section.stock_polylines)
            .or_else(|| bounds(&section.protected_polylines))
            .unwrap_or(([0.0; 2], [0.0; 2]));
        let lattice = Lattice::new(low, high, radius)?;
        let mut material = Mask::region(lattice, &section.removable_polylines);
        material.intersect(&Mask::region(lattice, &section.stock_polylines));
        material.subtract(&Mask::region(lattice, &section.protected_polylines));
        Ok(Self {
            frame,
            recent: RecentSweeps::new(&material, radius),
            pitch: radius / CELLS_PER_RADIUS,
            aim: level.max_engagement_rad.to_degrees(),
            world_depth,
        })
    }

    fn motion(&self, a: PathPoint, b: PathPoint) -> Option<Motion> {
        Motion::new(
            0,
            &self.frame.local_path_point(a, self.world_depth),
            &self.frame.local_path_point(b, self.world_depth),
            self.frame.mm_per_unit.recip(),
        )
    }

    /// Stamp the cutting part of a committed move using the verifier's
    /// floor clips, sample spacing and axial-entry footprint.
    pub(crate) fn stamp(&mut self, a: PathPoint, b: PathPoint) -> Result<(), String> {
        if b.kind != MoveKind::Plunge && (!cutting(b.kind) || b.kind == MoveKind::Lead) {
            return Ok(());
        }
        let Some(motion) = self.motion(a, b) else {
            return Ok(());
        };
        let Some((start, end)) = motion.active_interval(0.0) else {
            return Ok(());
        };
        let lateral = motion.planar * (end - start);
        if b.kind != MoveKind::Plunge && lateral > EPS {
            let samples = sample_count(lateral, self.pitch)?;
            self.recent.stamp(motion.point(start));
            for i in 1..=samples {
                let t = start + (end - start) * (i as f64 / samples as f64);
                self.recent.stamp(motion.point(t));
            }
        } else {
            self.recent.stamp(motion.point(end));
        }
        Ok(())
    }

    /// Probe a floor chord without changing either accepted stock or its
    /// disc age. Refine the same near-ceiling samples as the path verifier.
    pub(crate) fn certify(
        &self,
        a: Point,
        b: Point,
        allowance: bool,
    ) -> Result<f64, AngularRefusal> {
        let floor_point = |[x, y]: Point| PathPoint {
            x,
            y,
            z_chart_depth: self.world_depth,
            kind: MoveKind::Cut,
        };
        let Some(motion) = self.motion(floor_point(a), floor_point(b)) else {
            return Ok(0.0);
        };
        let radius = self.recent.radius;
        let inset = radius * ARC_INSET_FRACTION;
        let samples =
            sample_count(motion.planar, self.pitch).map_err(|_| AngularRefusal::Sampling)?;
        let heading = motion.heading();
        let normal = 1.10 * self.aim;
        let finishing = 1.25 * self.aim;
        let limit = if allowance { finishing } else { normal };
        static ANGLES: OnceLock<EngagementAngles> = OnceLock::new();
        let angles = ANGLES.get_or_init(engagement_angles);
        let mut probe = Probe::new(&self.recent);
        probe.stamp(motion.point(0.0));
        let mut peak: f64 = 0.0;
        for i in 1..=samples {
            let point = motion.point(i as f64 / samples as f64);
            let sides =
                forward_engagement(|p| probe.occupied(p), point, heading, angles, radius, inset);
            if sides[usize::from(!self.frame.reflected)] > 0 {
                let [right, left] = if self.frame.reflected {
                    [sides[1], sides[0]]
                } else {
                    sides
                };
                return Err(AngularRefusal::Direction {
                    at: self.frame.world(point),
                    right_deg: engagement_degrees([right, 0]),
                    left_deg: engagement_degrees([0, left]),
                });
            }
            let binned = engagement_degrees(sides);
            let measured = verification_angle(binned, self.aim, || {
                refined_engagement_deg(|p| probe.occupied(p), point, heading, radius, inset)
            });
            if measured > limit {
                return Err(AngularRefusal::Load {
                    at: self.frame.world(point),
                    binned_deg: binned,
                    measured_deg: measured,
                    limit_deg: limit,
                });
            }
            peak = peak.max(measured);
            probe.stamp(point);
        }
        Ok(peak)
    }
}
