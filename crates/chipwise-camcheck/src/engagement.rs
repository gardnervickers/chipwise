//! Engagement evidence on the decoded L4 replay clock.

use std::collections::BTreeMap;

use chipwise_dexel::stock::PoseMove;
use chipwise_geom::Point3;
use chipwise_stockview::{EngagementDensity, ReplayEngagement};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{Case, Error, gate::Location, posted::PostedReplay};

/// A sampled engagement extremum, percentile, or air cut on the posted replay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngagementWitness {
    /// One-based line number in the posted NC text.
    pub line: usize,
    /// Time in seconds on the decoded replay clock.
    pub time_s: f64,
    /// Canonical provenance and sampled part-frame tool tip.
    pub location: Location,
}

/// Sampling coverage and witnesses for the posted engagement metrics.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EngagementEvidence {
    /// Maximum cutter travel between path sample intervals, in millimetres.
    pub path_step_mm: f64,
    /// Total duration of decoded cutting-intent feeds in seconds.
    pub eligible_time_s: f64,
    /// Duration represented by resolved engaged samples, in seconds.
    pub engaged_time_s: f64,
    /// Duration represented by samples with no detected engagement, in seconds.
    pub air_time_s: f64,
    /// Eligible duration without a resolved sample, in seconds.
    pub unresolved_time_s: f64,
    /// Peak angular engagement witness.
    pub max_angle: Option<EngagementWitness>,
    /// Witness at the engaged-time-weighted angular p95.
    pub p95_angle: Option<EngagementWitness>,
    /// Peak axial engagement witness.
    pub max_axial: Option<EngagementWitness>,
    /// First resolved air-cut witness.
    pub first_air: Option<EngagementWitness>,
}

/// Sampled stock engagement of independently decoded cutting feeds.
#[derive(Debug, Default)]
pub struct PostedEngagement {
    /// Maximum resolved angle over the engaged samples, in degrees.
    pub max_angle_deg: Option<f64>,
    /// Inverse weighted empirical CDF at 95% of resolved engaged time, in degrees.
    pub p95_angle_deg: Option<f64>,
    /// Maximum sampled axial extent among resolved engaged samples, in millimetres.
    pub max_axial_mm: Option<f64>,
    /// Air duration divided by resolved cutting-feed duration. No eligible or
    /// no resolved time gives `None`. Fully resolved all-air gives `Some(1.0)`.
    pub air_fraction: Option<f64>,
    /// Coverage and witnesses, including the time omitted as unresolved.
    pub evidence: EngagementEvidence,
}

#[derive(Clone, Copy)]
struct Sample {
    time_s: f64,
    duration_s: f64,
    tip: Point3,
    contact: Contact,
}

#[derive(Clone, Copy)]
enum Contact {
    Engaged { angle_deg: f64, axial_mm: f64 },
    Air,
    Unresolved,
}

pub(crate) fn measure(
    case: &Case,
    replay: &PostedReplay,
    path_step_mm: f64,
) -> Result<PostedEngagement, Error> {
    if !path_step_mm.is_finite() || path_step_mm <= 0.0 {
        return Err(Error::Invalid(
            "Engagement path step must be finite and positive".into(),
        ));
    }
    let stock = &*replay.sweep.simulation;
    let motion = &replay.sweep.motion;
    let profiles: BTreeMap<_, _> = case
        .tools
        .iter()
        .map(|tool| {
            let assembly = tool.assembly()?;
            let density = EngagementDensity {
                axial_step_mm: stock.resolution_mm().max(0.1),
                path_step_mm: Some(path_step_mm),
                ..EngagementDensity::default()
            };
            let probe = ReplayEngagement::new(assembly.profile(), density)
                .map_err(|error| Error::Oracle(error.to_string()))?;
            Ok((tool.number(), probe))
        })
        .collect::<Result<_, Error>>()?;
    let removed = stock.removed_volume_by_line();
    let index = stock.engagement_index();
    let eligible = |movement: &PoseMove| {
        !replay.commanded_rapid[movement.line - 1] && !movement.rapid && movement.t1 > movement.t0
    };
    let series = motion
        .moves
        .par_iter()
        .with_min_len(32)
        .map(|movement| {
            if !eligible(movement) {
                return Ok(Vec::new());
            }
            let has_removal = removed
                .get(&movement.line)
                .is_some_and(|&volume| volume > 0.0);
            if !has_removal {
                // The volumetric replay attributes no removal to this sweep segment.
                // Avoid mistaking grazing contact with the previous cut for removal.
                return Ok(vec![Sample {
                    tip: Point3::from_array(movement.from.tip)
                        .lerp(Point3::from_array(movement.to.tip), 0.5),
                    time_s: movement.t0.midpoint(movement.t1),
                    duration_s: movement.t1 - movement.t0,
                    contact: Contact::Air,
                }]);
            }
            let probe = movement
                .tool
                .and_then(|tool| profiles.get(&tool))
                .ok_or_else(|| Error::Oracle("Missing cutter for posted engagement".into()))?;
            let readings = match probe.sample_move(&index, movement) {
                Ok(readings) => readings,
                Err(chipwise_stockview::StockError::LimitExceeded(_)) => return Ok(Vec::new()),
                Err(error) => return Err(Error::Oracle(error.to_string())),
            };
            // Removal with no detected contact leaves this segment unresolved.
            // The ring and path spacing can miss a short or thin cut.
            if readings
                .iter()
                .all(|sample| sample.engagement.axial_extent_mm.is_none())
            {
                return Ok(Vec::new());
            }
            Ok(readings
                .into_iter()
                .map(|sample| {
                    let engagement = sample.engagement;
                    let contact = if engagement.summary_uses_unresolved {
                        Contact::Unresolved
                    } else if engagement.axial_extent_mm.is_none() {
                        Contact::Air
                    } else {
                        Contact::Engaged {
                            angle_deg: engagement.max_angle_rad.to_degrees(),
                            axial_mm: engagement.ap_mm,
                        }
                    };
                    Sample {
                        time_s: sample.time_s,
                        duration_s: sample.duration_s,
                        tip: sample.pose.tip,
                        contact,
                    }
                })
                .collect())
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let mut result = PostedEngagement::default();
    result.evidence.path_step_mm = path_step_mm;
    let mut angles = Vec::new();
    for (movement, samples) in motion.moves.iter().zip(series) {
        if !eligible(movement) {
            continue;
        }
        let duration_s = movement.t1 - movement.t0;
        result.evidence.eligible_time_s += duration_s;
        if samples.is_empty() {
            result.evidence.unresolved_time_s += duration_s;
        }
        let witness = |sample: Sample| EngagementWitness {
            line: replay.physical_lines[movement.line - 1],
            time_s: sample.time_s,
            location: Location::from_origin(&motion.origins[movement.line - 1], sample.tip),
        };
        for sample in samples {
            match sample.contact {
                Contact::Engaged {
                    angle_deg,
                    axial_mm,
                } => {
                    result.evidence.engaged_time_s += sample.duration_s;
                    angles.push((angle_deg, sample.duration_s, movement.line, sample));
                    if result.max_angle_deg.is_none_or(|peak| angle_deg > peak) {
                        result.max_angle_deg = Some(angle_deg);
                        result.evidence.max_angle = Some(witness(sample));
                    }
                    if result.max_axial_mm.is_none_or(|peak| axial_mm > peak) {
                        result.max_axial_mm = Some(axial_mm);
                        result.evidence.max_axial = Some(witness(sample));
                    }
                }
                Contact::Air => {
                    result.evidence.air_time_s += sample.duration_s;
                    result
                        .evidence
                        .first_air
                        .get_or_insert_with(|| witness(sample));
                }
                Contact::Unresolved => result.evidence.unresolved_time_s += sample.duration_s,
            }
        }
    }
    let resolved = result.evidence.air_time_s + result.evidence.engaged_time_s;
    result.air_fraction = (resolved > 0.0).then(|| result.evidence.air_time_s / resolved);
    angles.sort_by(|a, b| a.0.total_cmp(&b.0));
    let threshold_s = result.evidence.engaged_time_s * 0.95;
    let mut time_s = 0.0;
    for (angle, duration, line, sample) in angles {
        time_s += duration;
        if time_s >= threshold_s {
            result.p95_angle_deg = Some(angle);
            result.evidence.p95_angle = Some(EngagementWitness {
                line: replay.physical_lines[line - 1],
                time_s: sample.time_s,
                location: Location::from_origin(&motion.origins[line - 1], sample.tip),
            });
            break;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use chipwise_dexel::stock::StockShape;
    use chipwise_geom::{Curve3, Unit3, Vec3};
    use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};
    use chipwise_tools::ToolKind;

    use super::*;
    use crate::{L4Options, Operation, posted::post_case};

    fn coupon(axis: Unit3, segments: usize, repeat: bool, kind: MoveKind, depth: f64) -> Case {
        let part =
            crate::coupon::box_mesh(Point3::new(0.0, -4.0, -2.0), Point3::new(8.0, 4.0, -1.5))
                .unwrap();
        let mut case = Case::from_mesh(
            "coupon/engagement",
            "Engagement slot",
            part,
            StockShape::Box {
                min: [0.0, -4.0, -2.0],
                max: [8.0, 4.0, 0.0],
            },
        );
        case.tools = vec![crate::coupon::tool(
            "slot-flat",
            1,
            ToolKind::FlatEndmill,
            2.0,
            3.0,
            12.0,
            None,
        )];
        let at = |i: usize| Point3::new(-3.0 + 14.0 * i as f64 / segments as f64, 0.0, -depth);
        let movement = |i, j| Move {
            curve: Curve3::Line {
                from: at(i),
                to: at(j),
            },
            kind,
            feed: if kind == MoveKind::Rapid {
                Feed::Rapid
            } else {
                Feed::PerMinute(60.0)
            },
            tag: Default::default(),
        };
        let mut moves = (0..segments)
            .map(|i| movement(i, i + 1))
            .collect::<Vec<_>>();
        if repeat {
            moves.extend((0..segments).rev().map(|i| movement(i + 1, i)));
        }
        case.operations.push(Operation {
            path: Toolpath {
                op: OpId("slot".into()),
                tool: ToolId("slot-flat".into()),
                spans: vec![Span::ConstantAxis { axis, moves }],
                tolerance: Default::default(),
            },
            allowance_mm: 0.0,
            target_faces: Vec::new(),
        });
        case
    }

    fn replay(case: &Case, machine: &str) -> PostedReplay {
        post_case(case, L4Options::new(machine))
            .unwrap()
            .replay(case, 0.12)
            .unwrap()
    }

    #[test]
    fn posted_engagement_slot_repeat_and_witnesses() {
        let case = coupon(Unit3::Z, 1, true, MoveKind::Cut, 0.72);
        let replay = replay(&case, "xyz");
        let metrics = replay.measure(&case, 0.12).unwrap();
        let evidence = metrics.engagement_evidence.as_ref().unwrap();
        assert!(
            (metrics.engagement_max_deg.unwrap() - 180.0).abs() < 4.0,
            "{metrics:?}"
        );
        assert!((metrics.engagement_p95_deg.unwrap() - 180.0).abs() < 4.0);
        assert!((metrics.axial_engagement_max_mm.unwrap() - 0.72).abs() < 0.15);
        assert!(
            (metrics.air_cut_fraction.unwrap() - 19.0 / 28.0).abs() < 0.04,
            "{evidence:?}"
        );
        let peak = evidence.max_angle.as_ref().unwrap();
        assert_eq!(peak.location.op_id.as_deref(), Some("slot"));
        assert_eq!(peak.location.item, Some(0));
        assert_eq!(peak.line, replay.physical_lines[0]);
        assert!(replay.sweep.motion.moves[0].t0 < peak.time_s);
        assert!(peak.time_s < replay.sweep.motion.moves[0].t1);

        let repeated = post_case(&case, L4Options::new("xyz")).unwrap();
        assert!(
            repeated
                .program
                .text
                .lines()
                .nth(peak.line - 1)
                .unwrap()
                .contains("X11")
        );
    }

    #[test]
    fn posted_engagement_tilted_and_empty() {
        let axis = Unit3::new(Vec3::new(0.0, 0.5, 0.75_f64.sqrt())).unwrap();
        let case = coupon(axis, 1, false, MoveKind::Cut, 0.72);
        let tilted = replay(&case, "xyzac-table-table")
            .engagement(&case, 0.25)
            .unwrap();
        assert!(
            (tilted.max_angle_deg.unwrap() - 180.0).abs() < 4.0,
            "{tilted:?}"
        );
        // The cutter can reach the top stock plane via its tilted flank up to
        // (depth + radius*sin(tilt))/cos(tilt) above its tip.
        let expected = (0.72 + 0.5) / 0.75_f64.sqrt();
        assert!(
            (tilted.max_axial_mm.unwrap() - expected).abs() < 0.23,
            "{tilted:?}"
        );

        let case = coupon(Unit3::Z, 1, false, MoveKind::Cut, -4.0);
        let empty = replay(&case, "xyz").engagement(&case, 0.25).unwrap();
        assert_eq!(empty.max_angle_deg, None);
        assert_eq!(empty.p95_angle_deg, None);
        assert_eq!(empty.max_axial_mm, None);
        assert_eq!(empty.air_fraction, Some(1.0));
        assert!(empty.evidence.eligible_time_s > 0.0);
        assert_eq!(empty.evidence.unresolved_time_s, 0.0);
    }

    #[test]
    fn posted_engagement_unresolved_and_no_eligible_motion() {
        let case = coupon(Unit3::Z, 1, false, MoveKind::Cut, 0.08);
        let thin = replay(&case, "xyz").engagement(&case, 0.25).unwrap();
        assert!(thin.evidence.unresolved_time_s > 7.0, "{thin:?}");
        assert_eq!(thin.max_angle_deg, None);
        assert_eq!(thin.max_axial_mm, None);
        let evidence = thin.evidence;
        assert!(
            (evidence.eligible_time_s - evidence.air_time_s - evidence.unresolved_time_s).abs()
                < 1e-9
        );

        let case = coupon(Unit3::Z, 1, false, MoveKind::Rapid, -4.0);
        let travel = replay(&case, "xyz").engagement(&case, 0.25).unwrap();
        assert_eq!(travel.evidence.eligible_time_s, 0.0);
        assert_eq!(travel.air_fraction, None);
    }

    #[test]
    fn posted_engagement_uses_changed_decoded_nc() {
        let case = coupon(Unit3::Z, 1, false, MoveKind::Cut, 0.72);
        let mut posted = post_case(&case, L4Options::new("xyz")).unwrap();
        assert!(posted.program.text.contains("X11"));
        // Keep the canonical slot and line map, but stop the NC before stock.
        posted.program.text = posted.program.text.replace("X11", "X-2");
        let changed = posted.replay(&case, 0.12).unwrap();
        assert!(changed.fidelity_gates.iter().any(|gate| !gate.pass));
        let measured = changed.engagement(&case, 0.25).unwrap();
        assert_eq!(measured.air_fraction, Some(1.0));
        assert_eq!(measured.max_angle_deg, None);
    }

    #[test]
    fn posted_engagement_subdivision_and_convergence() {
        let case = coupon(Unit3::Z, 1, false, MoveKind::Cut, 0.72);
        let whole = replay(&case, "xyz");
        let coarse = whole.engagement(&case, 7.1).unwrap();
        let medium = whole.engagement(&case, 0.8).unwrap();
        let fine = whole.engagement(&case, 0.095).unwrap();
        let reference = 5.0 / 14.0;
        let error =
            |evidence: &PostedEngagement| (evidence.air_fraction.unwrap() - reference).abs();
        assert!(
            error(&fine) < error(&medium) && error(&medium) < error(&coarse),
            "{coarse:?}\n{medium:?}\n{fine:?}"
        );
        assert!(error(&fine) < 0.02, "{fine:?}");

        let case = coupon(Unit3::Z, 7, false, MoveKind::Cut, 0.72);
        let subdivided = replay(&case, "xyz").engagement(&case, 0.095).unwrap();
        assert!(
            (subdivided.air_fraction.unwrap() - fine.air_fraction.unwrap()).abs() < 0.025,
            "{subdivided:?}\n{fine:?}"
        );
        assert!((subdivided.p95_angle_deg.unwrap() - fine.p95_angle_deg.unwrap()).abs() < 4.0);
        assert_eq!(subdivided.max_axial_mm, fine.max_axial_mm);
    }
}
