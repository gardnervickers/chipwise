use chipwise_camcore::{
    pattern::{DirectionHint, Pass, PassInfo},
    pipeline::{OpInput, PlanEnv, PlanError, PlanErrorKind, Stage},
};
use chipwise_contact::{ToolPose, gouge};
use chipwise_cutter::{Profile, ProfilePoint, ProfileSegment, SegmentRole};
use chipwise_geom::{Bvh, Point3, Unit3, Vec3};
use chipwise_toolpath::{Contact, MoveKind, MoveTag, PoseSample};

use super::{
    SwarfDeviation, SwarfDirection, SwarfOptions, SwarfPassReport, SwarfReport,
    geometry::{MAX_SAMPLES, Ruling, Wall, tangent},
    invalid,
};

#[derive(Clone, Copy)]
struct Flank {
    start: ProfilePoint,
    end: ProfilePoint,
    angle: f64,
}

impl Flank {
    fn new(profile: &Profile) -> Option<Self> {
        let (start, end) = profile
            .segments()
            .iter()
            .filter_map(|segment| match *segment {
                ProfileSegment::Line {
                    start,
                    end,
                    role: SegmentRole::Cutting,
                } if end.z > start.z && start.r.max(end.r) > 0.0 => Some((start, end)),
                _ => None,
            })
            .max_by(|a, b| (a.1.z - a.0.z).total_cmp(&(b.1.z - b.0.z)))?;
        Some(Self {
            start,
            end,
            angle: (end.r - start.r).atan2(end.z - start.z),
        })
    }

    fn length(self) -> f64 {
        (self.end.z - self.start.z).hypot(self.end.r - self.start.r)
    }

    fn lower_contact(self) -> f64 {
        self.start.z * self.angle.cos() + self.start.r * self.angle.sin()
    }
}

pub(super) fn passes(
    walls: Vec<Wall>,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    opt: SwarfOptions,
) -> Result<(Vec<Pass>, SwarfReport), PlanError> {
    let first = walls
        .first()
        .and_then(|wall| wall.rulings.first())
        .copied()
        .ok_or_else(|| {
            invalid(
                &job.op,
                None,
                "Select at least one swarf wall or supply paired guides.",
            )
        })?;
    // The assembly determines the exposed flute. The cutter alone includes
    // surfaces that may be covered by a neck, shank, or holder.
    let flank = Flank::new(env.assembly.profile()).ok_or_else(|| {
        invalid(
            &job.op,
            Some(first.mid),
            "The assembly has no exposed straight cutting flank.",
        )
    })?;
    if opt.axial_step_mm.is_some_and(|step| step > flank.length()) {
        return Err(invalid(
            &job.op,
            Some(first.mid),
            "The axial step exceeds the usable flute length.",
        ));
    }
    let mut passes = Vec::new();
    let mut report = SwarfReport::default();
    let cutter = env.assembly.cutter().profile();
    for wall in walls {
        let bvh = wall.mesh.as_ref().map(Bvh::new);
        let surface = bvh.as_ref().unwrap_or(env.part_bvh);
        let mut maximum: f64 = 0.0;
        let mut longest = first.mid;
        for ruling in &wall.rulings {
            let available = ruling.length - opt.floor_offset_mm;
            if available <= 0.0 {
                return Err(invalid(
                    &job.op,
                    Some(ruling.lower),
                    "The floor offset leaves no usable wall on this ruling.",
                ));
            }
            let extra = (available - flank.lower_contact() - flank.length()).max(0.0);
            if extra > maximum {
                longest = ruling.upper;
                maximum = extra;
            }
        }
        let single_pass_slack = 1e-8;
        if maximum > single_pass_slack && opt.axial_step_mm.is_none() {
            return Err(invalid(
                &job.op,
                Some(longest),
                format!(
                    "The wall exceeds the exposed flute reach by {maximum:.4} mm. Supply an axial step or a longer exposed flute."
                ),
            ));
        }
        let step = opt.axial_step_mm.unwrap_or(flank.length());
        let levels = if maximum > single_pass_slack {
            (maximum / step).ceil() + 1.0
        } else {
            1.0
        };
        if !levels.is_finite() || levels * wall.rulings.len() as f64 > MAX_SAMPLES as f64 {
            return Err(invalid(
                &job.op,
                Some(longest),
                "The axial step requires too many swarf poses.",
            ));
        }
        for layer in 0..levels as usize {
            let mut samples = Vec::with_capacity(wall.rulings.len());
            let mut previous = None;
            let id = u32::try_from(passes.len())
                .map_err(|_| invalid(&job.op, None, "Too many swarf passes."))?;
            let mut two_point = SwarfDeviation::zero(wall.rulings[0].mid);
            let mut refined = two_point;
            let mut reverse = false;
            for (i, ruling) in wall.rulings.iter().copied().enumerate() {
                env.cancellation.check(&job.op, Stage::Contact)?;
                let highest =
                    (ruling.length - opt.floor_offset_mm - flank.lower_contact() - flank.length())
                        .max(0.0);
                let remaining = (levels - 1.0 - layer as f64) / (levels - 1.0).max(1.0);
                let depth = opt.floor_offset_mm + highest * remaining;
                let tangent = tangent(&wall.rulings, i);
                let fit = Fit {
                    ruling,
                    flank,
                    cutter,
                    surface,
                    analytic: wall.analytic,
                    depth,
                    job,
                    env,
                    opt,
                };
                let (pose, baseline, optimized) = fit.solve(&mut report.pose_gouge_checks)?;
                two_point.merge(baseline);
                refined.merge(optimized);
                if let Some(previous) = previous {
                    let prev: ToolPose = previous;
                    let guide_length = ruling.mid.distance(wall.rulings[i - 1].mid);
                    let turn = prev.axis.angle_to(&pose.axis).to_degrees();
                    if turn > opt.max_fanning_deg_per_mm * guide_length + 1e-8 {
                        return Err(PlanError::new(
                            &job.op,
                            Stage::AxisPolicy,
                            Some(ruling.mid),
                            PlanErrorKind::ToleranceNotAchievable,
                            format!(
                                "Swarf face {} turns {:.3} degrees/mm, above the {:.3} degrees/mm fanning limit.",
                                ruling.face.0,
                                turn / guide_length,
                                opt.max_fanning_deg_per_mm,
                            ),
                        ));
                    }
                } else {
                    let climb_travel = ruling.normal.get().cross(ruling.axis.get());
                    reverse = (tangent.dot(climb_travel) > 0.0)
                        != (opt.direction == SwarfDirection::Climb);
                }
                previous = Some(pose);
                samples.push(PoseSample {
                    tip: pose.tip,
                    axis: pose.axis,
                    kind: MoveKind::Cut,
                    feed: job.feeds.for_kind(MoveKind::Cut),
                    contact: Some(Contact {
                        point: ruling.contact,
                        normal: ruling.normal,
                    }),
                    tag: MoveTag {
                        pass: Some(id),
                        source: vec![ruling.face.0],
                        ..MoveTag::default()
                    },
                });
            }
            let mut info = PassInfo::cut(id, job.depth);
            if reverse {
                samples.reverse();
                info.direction = DirectionHint::Reverse;
            }
            let samples = cap_tip_segments(samples, surface, job, opt)?;
            report.passes.push(SwarfPassReport {
                pass: id,
                face: wall.face,
                two_point,
                refined,
            });
            passes.push(Pass::Poses { info, samples });
        }
    }
    Ok((passes, report))
}

struct Fit<'a, 'env> {
    ruling: Ruling,
    flank: Flank,
    cutter: &'a Profile,
    surface: &'a Bvh<'a>,
    analytic: bool,
    depth: f64,
    job: &'a OpInput<'a>,
    env: &'a PlanEnv<'env>,
    opt: SwarfOptions,
}

impl Fit<'_, '_> {
    fn solve(
        &self,
        queries: &mut usize,
    ) -> Result<(ToolPose, SwarfDeviation, SwarfDeviation), PlanError> {
        let r = self.ruling;
        let along = r.axis.get();
        let outward = r.normal.get();
        let (sin, cos) = self.flank.angle.sin_cos();
        let axis = Unit3::new(along * cos + outward * sin)
            .ok_or_else(|| self.invalid("Invalid profile-adjusted spindle direction."))?;
        let radial = outward * cos - along * sin;
        let start = r.lower + along * (self.depth + self.flank.lower_contact());
        let tip = start + radial * self.flank.start.r - axis.get() * self.flank.start.z
            + outward * self.job.allowance;
        let baseline_pose = ToolPose { tip, axis };
        let points = self.witnesses();
        let mut baseline = self.deviation(baseline_pose, &points)?;
        self.add_gouge(baseline_pose, &mut baseline, queries)?;
        if self.opt.max_tilt_deg == 0.0
            || (self.analytic && baseline.max() <= self.env.tolerance.total() / 8.0)
        {
            return Ok((baseline_pose, baseline, baseline));
        }

        let mut best = Candidate {
            pose: baseline_pose,
            deviation: baseline,
        };
        let center = tip + axis.get() * (self.flank.start.z.midpoint(self.flank.end.z));
        let across = along.cross(outward);
        let mut tilt = [0.0_f64; 2];
        let limit = self.opt.max_tilt_deg.to_radians();
        let mut local = Candidate {
            pose: baseline_pose,
            deviation: self.deviation(baseline_pose, &points)?,
        };
        // Minimize the sampled meridian error within a disc about the initial
        // axis, maintaining the ruling height of the tip as the tool tilts.
        for scale in [0.5, 0.25, 0.125, 0.0625] {
            let mut chosen = tilt;
            for [x, y] in [[0.0, 0.0], [-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]] {
                let trial = [tilt[0] + x * limit * scale, tilt[1] + y * limit * scale];
                if trial[0].hypot(trial[1]) > limit {
                    continue;
                }
                let Some(axis) =
                    Unit3::new(axis.get() + outward * trial[0].tan() + across * trial[1].tan())
                else {
                    continue;
                };
                if baseline_pose.axis.angle_to(&axis) > limit {
                    continue;
                }
                let axial = axis.get().dot(along);
                if axial <= 1e-6 {
                    continue;
                }
                let dz = (center - tip).dot(along) / axial;
                let pose = ToolPose {
                    tip: center - axis.get() * dz,
                    axis,
                };
                let trial_candidate = self.balance(pose, &points)?;
                if trial_candidate.deviation.max() + 1e-9 < local.deviation.max() {
                    local = trial_candidate;
                    chosen = trial;
                }
            }
            tilt = chosen;
        }

        if local.pose != baseline_pose {
            self.add_gouge(local.pose, &mut local.deviation, queries)?;
            if local.deviation.max() < best.deviation.max() {
                best = local;
            }
        }
        // The full-part query also catches stock intrusion away from the
        // sampled ruling. Candidate offsets include a minimax compromise
        // and a conservative positive shift when a pose approaches the
        // shared pipeline's permitted gouge.
        let allowance = self.env.tolerance.total();
        for candidate in [best, local] {
            let cut = candidate.deviation.max_overcut.mm;
            let stock = candidate.deviation.max_undercut.mm;
            let balance = (cut - stock).max(0.0) * 0.5;
            let safe = cut - allowance * 0.30;
            let offset = balance.max(safe);
            if offset <= 1e-8 {
                continue;
            }
            let pose = ToolPose {
                tip: candidate.pose.tip + outward * offset,
                ..candidate.pose
            };
            let mut deviation = self.deviation(pose, &points)?;
            self.add_gouge(pose, &mut deviation, queries)?;
            if deviation.max() + 1e-9 < best.deviation.max()
                || (best.deviation.max_overcut.mm > allowance * 0.8
                    && deviation.max_overcut.mm < best.deviation.max_overcut.mm)
            {
                best = Candidate { pose, deviation };
            }
        }
        Ok((best.pose, baseline, best.deviation))
    }

    fn witnesses(&self) -> Vec<Point3> {
        let r = self.ruling;
        let end = (self.depth + self.flank.lower_contact() + self.flank.length()).min(r.length);
        (0..=16)
            .map(|i| {
                let station = self.depth + (end - self.depth) * f64::from(i) / 16.0;
                let point = r.lower + r.axis.get() * station;
                let fit = if self.analytic {
                    point
                } else {
                    self.surface
                        .closest_point(point, self.opt.near_ruled_tolerance_mm)
                        .map_or(point, |hit| hit.point)
                };
                fit + r.normal.get() * self.job.allowance
            })
            .collect()
    }

    fn deviation(&self, pose: ToolPose, points: &[Point3]) -> Result<SwarfDeviation, PlanError> {
        let axis = pose.axis.get();
        let mut deviation = SwarfDeviation::zero(self.ruling.mid);
        for &point in points {
            let rel = point - pose.tip;
            let z = rel.dot(axis);
            let radius = (rel - axis * z).length();
            let distance = self
                .cutter
                .signed_distance(radius, z)
                .map_err(|error| self.invalid(error.to_string()))?;
            deviation.record(
                distance,
                point - self.ruling.normal.get() * self.job.allowance,
            );
        }
        Ok(deviation)
    }

    fn balance(&self, pose: ToolPose, points: &[Point3]) -> Result<Candidate, PlanError> {
        let deviation = self.deviation(pose, points)?;
        let radial = (deviation.max_overcut.mm - deviation.max_undercut.mm) * 0.5;
        let shifted = ToolPose {
            tip: pose.tip + self.ruling.normal.get() * radial,
            ..pose
        };
        let balanced = self.deviation(shifted, points)?;
        if balanced.max() < deviation.max() {
            Ok(Candidate {
                pose: shifted,
                deviation: balanced,
            })
        } else {
            Ok(Candidate { pose, deviation })
        }
    }

    fn add_gouge(
        &self,
        pose: ToolPose,
        deviation: &mut SwarfDeviation,
        queries: &mut usize,
    ) -> Result<(), PlanError> {
        *queries += 1;
        let tolerance = (self.env.tolerance.total() / 12.0).clamp(1e-5, 0.002);
        let report = chipwise_camcore::pipeline::measure_pose_gouge(|| {
            gouge(self.env.scene, self.env.assembly, pose, tolerance)
        })
        .map_err(|error| {
            PlanError::new(
                &self.job.op,
                Stage::Contact,
                Some(pose.tip),
                PlanErrorKind::Contact(Box::new(error.clone())),
                error.to_string(),
            )
        })?;
        deviation.record(
            -report.depth,
            report.witness_part_point.unwrap_or(self.ruling.contact),
        );
        Ok(())
    }

    fn invalid(&self, message: impl Into<String>) -> PlanError {
        invalid(&self.job.op, Some(self.ruling.mid), message)
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    pose: ToolPose,
    deviation: SwarfDeviation,
}

fn cap_tip_segments(
    samples: Vec<PoseSample>,
    surface: &Bvh<'_>,
    job: &OpInput<'_>,
    opt: SwarfOptions,
) -> Result<Vec<PoseSample>, PlanError> {
    let Some(first) = samples.first() else {
        return Ok(samples);
    };
    let mut capped = vec![first.clone()];
    for edge in samples.windows(2) {
        let (a, b) = (&edge[0], &edge[1]);
        let n = (a.tip.distance(b.tip) / opt.max_segment_mm).ceil().max(1.0);
        if !n.is_finite() || capped.len() as f64 + n > MAX_SAMPLES as f64 {
            return Err(invalid(
                &job.op,
                Some(a.tip),
                "The tool-tip segment cap requires too many poses.",
            ));
        }
        for i in 1..n as usize {
            let t = i as f64 / n;
            let tip = a.tip.lerp(b.tip, t);
            let axis = axis_at(a.axis, b.axis, t).ok_or_else(|| {
                invalid(
                    &job.op,
                    Some(tip),
                    "Cannot interpolate opposite swarf axes.",
                )
            })?;
            let mut sample = b.clone();
            sample.tip = tip;
            sample.axis = axis;
            if let Some((from, to)) = a.contact.zip(b.contact) {
                let point = from.point.lerp(to.point, t);
                if let Some(hit) = surface.closest_point(point, opt.near_ruled_tolerance_mm) {
                    sample.contact = Some(Contact {
                        point: hit.point,
                        normal: hit.normal,
                    });
                    sample.tag.source = vec![hit.face.0];
                }
            }
            capped.push(sample);
        }
        capped.push(b.clone());
    }
    Ok(capped)
}

fn axis_at(a: Unit3, b: Unit3, t: f64) -> Option<Unit3> {
    let angle = a.angle_to(&b);
    let direction = if angle < 1e-8 {
        a.get().lerp(b.get(), t)
    } else if angle >= std::f64::consts::PI - 1e-12 {
        Vec3::ZERO
    } else {
        (a.get() * ((1.0 - t) * angle).sin() + b.get() * (t * angle).sin()) / angle.sin()
    };
    Unit3::new(direction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cutter::{Cutter, CutterShape};

    #[test]
    fn rounded_endmills_use_their_cylindrical_flanks() {
        for (shape, expected_start) in [
            (CutterShape::Ball { diameter: 4.0 }, 2.0),
            (
                CutterShape::Bull {
                    diameter: 4.0,
                    corner_radius: 0.5,
                },
                0.5,
            ),
        ] {
            let cutter = Cutter::new(shape, 8.0).unwrap();
            let flank = Flank::new(cutter.profile()).unwrap();
            assert_eq!(flank.start.z, expected_start);
            assert_eq!(flank.start.r, 2.0);
            assert_eq!(flank.angle, 0.0);
        }
    }

    #[test]
    fn taper_correction_makes_the_cutting_side_parallel_to_the_ruling() {
        let angle = 5.0_f64.to_radians();
        let cutter = Cutter::new(
            CutterShape::TaperedFlat {
                tip_diameter: 2.0,
                half_angle: angle,
                length: 8.0,
            },
            8.0,
        )
        .unwrap();
        let flank = Flank::new(cutter.profile()).unwrap();
        assert!((flank.angle - angle).abs() < 1e-12);
        let (sin, cos) = flank.angle.sin_cos();
        let axis = Vec3::Z * cos + Vec3::Y * sin;
        let radial = Vec3::Y * cos - Vec3::Z * sin;
        let contact = |p: ProfilePoint| axis * p.z - radial * p.r;
        let cutting_line = contact(flank.end) - contact(flank.start);
        assert!((cutting_line - Vec3::Z * flank.length()).length() < 1e-12);
    }
}
