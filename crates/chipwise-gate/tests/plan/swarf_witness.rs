//! Geometric check of a posted flat-end swarf gouge, independent of stock sampling.

use std::collections::BTreeMap;

use chipwise_camcheck::Case;
use chipwise_dexel::stock::StockShape;
use chipwise_gate::GateRun;
use chipwise_geom::{Aabb3, Bvh, Point3, Vec3, tolerance::ToleranceBudget};
use chipwise_kinematics::{Kinematics, LowerOptions, Pose, Setup, profiles};
use chipwise_post::{WorkOffset, tcp};
use chipwise_sim::motion::{Interpolation, JointMove, MoveKind, decode_with_tools};
use chipwise_tools::ToolKind;

use super::{MACHINE, POST};

pub(super) fn check_posted_gouge(case: &Case, face: &str, run: &GateRun) {
    let metrics = run.metrics.as_ref().unwrap();
    let peak = metrics
        .regions
        .iter()
        .filter(|region| region.gouge)
        .max_by(|left, right| left.max_mm.total_cmp(&right.max_mm))
        .expect("The blade partial swarf cut reports a positive gouge witness");
    assert_eq!(Some(&peak.location), metrics.gouge_location.as_ref());
    let point = peak.location.point_mm.expect("Gouge must name a point");
    let line = peak.line.expect("Posted gouge must name its NC line");
    let expected_depth = metrics.faces[face].gouge_max_mm;
    let StockShape::Box { min, max } = case.stock else {
        panic!("The blade witness expects a box blank")
    };
    assert!(
        (Aabb3 {
            min: min.into(),
            max: max.into()
        })
        .contains_point(point)
    );

    // Direct winding and nearest-triangle distance check the target mesh in
    // the part frame. Regions may store the depth through a voxel's f32 field.
    assert!(case.part.is_closed());
    let target = Bvh::new(&case.part);
    assert!(
        target.winding_number_exact(point) > 0.5,
        "{face}: {point:?}"
    );
    let hit = target.closest_point(point, f64::INFINITY).unwrap();
    assert!(case.face_sets[face].contains(&hit.face), "{face}: {hit:?}");
    assert!(hit.distance > 0.0 && hit.distance <= case.tolerance_mm);
    let bounds = case.part.bounds();
    let scale = bounds.min.length().max(bounds.max.length());
    for reported in [peak.max_mm, metrics.gouge_max_mm, expected_depth] {
        assert!(
            matches_depth(reported, hit.distance, scale),
            "{face}: depth {reported:.9} mm at line {line}, independent mesh depth {:.9} mm",
            hit.distance
        );
    }

    // Recover the decoder's controller configuration and provenance from
    // the retained lowering. All pose evaluations below use the posted bytes.
    let path = run.canonical.as_ref().unwrap();
    let lowered = run.lowered.as_ref().unwrap();
    let tool = case.tool(&path.tool.0).unwrap();
    let assembly = tool.assembly().unwrap();
    assert_eq!(tool.definition.kind, ToolKind::FlatEndmill);
    let geometry = &tool.definition.geometry;
    let flute = Flute {
        radius: geometry.diameter.unwrap() / 2.0,
        length: geometry.flute_length.unwrap(),
    };
    let gauge = tool
        .definition
        .assembly_gauge_length(tool.holder.as_ref())
        .unwrap_or(assembly.reach());
    let setup = Setup {
        work_offset: Some([0.0; 3]),
        gauge_lengths: BTreeMap::from([(path.tool.0.clone(), gauge)]),
        ..Setup::default()
    };
    let machine = profiles::named(MACHINE).unwrap();
    let kin = machine.kinematics(&setup).unwrap();
    let tolerance = case.validation_budget.unwrap_or_else(|| {
        ToleranceBudget::finishing()
            .scaled_to(case.tolerance_mm)
            .unwrap()
    });
    let lower_options = LowerOptions {
        tolerance,
        tool_axis_levers: BTreeMap::from([(path.tool.0.clone(), assembly.reach())]),
        ..Default::default()
    };
    let repost = tcp::post(
        &tcp::Request {
            lowered,
            machine: &machine,
            setup: &setup,
            tools: &BTreeMap::from([(
                path.tool.0.clone(),
                tcp::ToolAssignment {
                    number: tool.number(),
                    length_register: tool.number(),
                    comment: Some(tool.definition.post_comment(&path.tool.0)),
                },
            )]),
            operation_names: &BTreeMap::new(),
            work_offset: WorkOffset::G54,
            header_comments: std::slice::from_ref(&case.title),
            lowering_options: Some(&lower_options),
        },
        tcp::lookup(POST).unwrap().as_ref(),
        &tcp::Options::default(),
    )
    .unwrap();
    let text = run.posted_text.as_deref().unwrap();
    assert_eq!(repost.text, text);
    let config = tcp::commanded_config(&repost.machine_config, setup.start_joints);
    let decoded = decode_with_tools(
        text,
        &config,
        kin.as_ref(),
        &[],
        None,
        &repost.gauge_lengths,
    );

    let mut mapped = repost
        .decoded_moves
        .iter()
        .filter(|motion| motion.line == line);
    let source = lowered
        .moves()
        .nth(mapped.next().expect("Missing posted source").move_index)
        .unwrap();
    assert!(mapped.next().is_none(), "Ambiguous source for line {line}");
    assert!(
        source.semantic.is_cutting(),
        "Noncutting source for line {line}"
    );
    assert_eq!(peak.location.op_id.as_ref(), Some(&path.op.0));
    assert_eq!(peak.location.span, Some(source.source.span as usize));
    assert_eq!(peak.location.item, Some(source.source.index as usize));
    let mut decoded_at_line = decoded.moves.iter().filter(|motion| motion.line == line);
    let motion = decoded_at_line.next().expect("Missing decoded motion");
    assert!(
        decoded_at_line.next().is_none(),
        "Ambiguous motion for line {line}"
    );
    assert_eq!(motion.tool.map(|id| decoded.tools[id]), Some(tool.number()));
    let gap = flute.cutting_gap(motion, kin.as_ref(), point);
    assert!(
        gap.is_ok(),
        "{face}: NC line {line} cannot account for the {:.6} mm gouge at {point:?}: {gap:?}",
        hit.distance
    );
}

fn matches_depth(reported: f64, depth: f64, coordinate_scale: f64) -> bool {
    let roundoff = f64::from(f32::EPSILON) * depth + 128.0 * f64::EPSILON * coordinate_scale;
    reported > 0.0 && (reported - depth).abs() <= roundoff
}

#[derive(Clone, Copy)]
struct Flute {
    radius: f64,
    length: f64,
}

impl Flute {
    /// The point is in the finite cutting cylinder exactly when all three
    /// constraints are nonpositive. The tool axis points from tip to spindle.
    fn gap(self, pose: Pose, point: Point3) -> f64 {
        let delta = point - Point3::from_array(pose.tip);
        let axis = Vec3::from_array(pose.axis);
        let height = delta.dot(axis);
        (delta.cross(axis).length() - self.radius)
            .max(-height)
            .max(height - self.length)
    }

    fn cutting_gap(
        self,
        motion: &JointMove,
        kin: &dyn Kinematics,
        point: Point3,
    ) -> Result<f64, String> {
        if motion.kind != MoveKind::Linear
            || motion.interp != Interpolation::Tcp
            || motion.is_non_cutting()
            || motion.blend_mm != 0.0
        {
            return Err("expected an exact-path TCP cutting line".into());
        }
        let start = Point3::from_array(motion.pose(kin, 0.0).tip);
        let end = Point3::from_array(motion.pose(kin, 1.0).tip);
        let rotary_travel = (3..6)
            .map(|i| (motion.to[i] - motion.from[i]).abs().to_radians())
            .sum::<f64>();
        // TCP XYZ is affine, and each rotary contributes at most its angular
        // travel to the change in unit axis. The dot/cross products in gap()
        // therefore vary by at most this many mm per unit of path progress.
        let speed =
            start.distance(end) + point.distance(start).max(point.distance(end)) * rotary_travel;
        let max_rotary_angle = motion.from[3..]
            .iter()
            .chain(&motion.to[3..])
            .map(|angle| angle.abs().to_radians())
            .fold(0.0, f64::max);
        // Evaluate the rounded commands as written. Allow only f64 roundoff
        // at the coordinate and angle scale, with no allowance from the grid.
        let roundoff = 128.0
            * f64::EPSILON
            * (point.length()
                + start.length().max(end.length())
                + self.radius
                + self.length * (1.0 + max_rotary_angle));
        let gap_at = |f| self.gap(motion.pose(kin, f), point);
        let mut best = gap_at(0.0).min(gap_at(1.0));
        if best <= roundoff {
            return Ok(best);
        }
        let mut intervals = vec![(0.0_f64, 1.0_f64)];
        let mut unresolved = false;
        // A nearly tangent block may be too close to decide. Bound the work
        // and keep unresolved distinct from a point reached by the cutter.
        for _ in 0..4096 {
            let Some((lo, hi)) = intervals.pop() else {
                break;
            };
            let mid = lo.midpoint(hi);
            let gap = gap_at(mid);
            best = best.min(gap);
            if gap <= roundoff {
                return Ok(gap);
            }
            if gap - speed * (hi - lo) / 2.0 > roundoff {
                continue;
            }
            if mid == lo || mid == hi || (hi - lo) * speed <= roundoff {
                unresolved = true;
                continue;
            }
            intervals.push((mid, hi));
            intervals.push((lo, mid));
        }
        let cause = if unresolved || !intervals.is_empty() {
            "unresolved contact"
        } else {
            "outside the moving flute"
        };
        Err(format!("{cause}; closest probe gap {best:.9} mm"))
    }
}

#[test]
fn blade_witness_checks_between_poses_and_excludes_noncutting_motion() {
    let machine = profiles::named(MACHINE).unwrap();
    let kin = machine.kinematics(&Setup::default()).unwrap();
    let flute = Flute {
        radius: 0.3,
        length: 8.0,
    };
    let from = [4.0, -2.0, 7.0, 0.0, -30.0, 0.0];
    let to = [4.0, -2.0, 7.0, 0.0, 40.0, 0.0];
    let point = Point3::new(4.0, -2.0, 12.0);
    let cut = JointMove::new_tcp(MoveKind::Linear, from, to, 0.0, 1.0);
    for f in [0.0, 0.5, 1.0] {
        assert!(flute.gap(cut.pose(kin.as_ref(), f), point) > 0.0);
    }
    assert!(flute.cutting_gap(&cut, kin.as_ref(), point).is_ok());
    let reversed = JointMove::new_tcp(
        MoveKind::Linear,
        [4.0, -2.0, 7.0, 0.0, 160.0, 0.0],
        [4.0, -2.0, 7.0, 0.0, 170.0, 0.0],
        0.0,
        1.0,
    );
    assert!(flute.cutting_gap(&reversed, kin.as_ref(), point).is_err());
    assert!(
        flute
            .cutting_gap(&cut, kin.as_ref(), point + Vec3::Z * 4.0)
            .is_err()
    );
    let rapid = JointMove::new_tcp(MoveKind::Rapid, from, to, 0.0, 1.0);
    assert!(flute.cutting_gap(&rapid, kin.as_ref(), point).is_err());
}

#[test]
fn blade_witness_rejects_absent_or_underreported_depth() {
    let deflection = 0.037;
    let coordinate_scale = 21.0;
    assert!(matches_depth(
        f64::from(deflection as f32),
        deflection,
        coordinate_scale
    ));
    assert!(!matches_depth(0.0, deflection, coordinate_scale));
    assert!(!matches_depth(
        deflection / 2.0,
        deflection,
        coordinate_scale
    ));
}
