//! Validate canned and expanded cycles against the lowered moves.

use chipwise_gcode::{
    contract::{Interpolation, Severity},
    linuxcnc::PECK_BACKOFF_MM,
};
use chipwise_kinematics::Setup;
use chipwise_sim::motion::{decode_with_tools, interpret_with_kinematics};
use chipwise_toolpath::{MachineEvent, SpindleDirection};

use super::{
    CycleKind, ErrorKind, Feed, HoleCycle, HoleTarget, Job, LoweredItem, OpId, Options, Point3,
    Posted, Span, ToolId, Toolpath, Unit3, Vec3, lower, mount_rx, tcp,
};

const DIALECTS: [&str; 2] = ["iso-tcp", "linuxcnc-tcp"];

fn program(kind: CycleKind, angle: f64, retract: f64, depth: f64, peck: f64) -> Job {
    program_for_machine("xyzac-table-table", kind, angle, retract, depth, peck)
}

fn program_for_machine(
    profile: &str,
    kind: CycleKind,
    angle: f64,
    retract: f64,
    depth: f64,
    peck: f64,
) -> Job {
    let mut job = Job::new(profile, vec![]);
    let mut machine = job.machine.machine().clone();
    machine.rigid_tapping = true;
    job.machine = chipwise_kinematics::MachineModel::from_machine(&machine).unwrap();
    job.setup.work_from_part = mount_rx(0.23, [16.0, 1.0, -3.0]);
    job.setup.work_offset = Some([13.0, -22.0, 31.0]);
    let kin = job.machine.kinematics(&job.setup).unwrap();
    let rotary_reference = [2.0, 4.0, 6.0, angle, 0.0, 0.0];
    let axis = Unit3::new(kin.forward(rotary_reference).axis.into()).unwrap();
    let top = Point3::new(2.0, 4.0, 6.0);
    let entry = top + axis.get() * retract;
    job.setup.start_joints = Some([entry.x, entry.y, entry.z, angle, 0.0, 0.0]);
    let intent = HoleCycle {
        kind,
        feed: if profile == "xyz" && kind == CycleKind::RigidTap {
            Feed::PerRevolution(1.0)
        } else {
            Feed::PerMinute(120.0)
        },
        dwell_s: matches!(kind, CycleKind::Dwell | CycleKind::BoreDwell).then_some(0.3123456),
        peck: matches!(kind, CycleKind::Peck | CycleKind::ChipBreak).then_some(peck),
        reentry: (kind == CycleKind::Peck).then_some(PECK_BACKOFF_MM),
        lift: (kind == CycleKind::ChipBreak).then_some(PECK_BACKOFF_MM),
        shift: (kind == CycleKind::FineBore).then_some(0.1),
        shift_angle: (kind == CycleKind::FineBore).then_some(0.0),
        pitch: (kind == CycleKind::RigidTap).then_some(1.0),
    };
    let path = Toolpath {
        op: OpId("fixture-op".into()),
        tool: ToolId("tool".into()),
        spans: vec![
            Span::Event(MachineEvent::Spindle {
                rpm: 120.0,
                direction: SpindleDirection::Cw,
            }),
            Span::Cycle {
                axis,
                cycle: intent,
                holes: vec![
                    HoleTarget {
                        top,
                        depth,
                        retract,
                    },
                    HoleTarget {
                        top: top + Vec3::X * 3.0,
                        depth,
                        retract,
                    },
                ],
            },
        ],
        tolerance: Default::default(),
    };
    job.lowered = lower(&[path], &job.machine, &job.setup, &job.options, None)
        .unwrap_or_else(|e| panic!("{kind:?}, {angle}, {retract}: {e}"));
    job
}

fn check_decode(job: &Job, post: &Posted, canned: Option<&str>) {
    let kin = job.machine.kinematics(&Setup::default()).unwrap();
    let decoded = interpret_with_kinematics(
        &post.text,
        &post.machine_config,
        kin.as_ref(),
        &post.gauge_lengths,
    );
    if canned == Some("G33.1") {
        assert_eq!(decoded.diagnostics.len(), 2);
        assert!(decoded.diagnostics.iter().all(|d| {
            d.severity == Severity::Warning && d.code == "tapping_reversal_overtravel"
        }));
    } else {
        assert!(decoded.diagnostics.is_empty(), "{:?}", decoded.diagnostics);
    }
    let cycle = job
        .lowered
        .items
        .iter()
        .find_map(|item| match item {
            LoweredItem::Cycle(c) => Some(c),
            _ => None,
        })
        .unwrap();
    let moving: Vec<_> = decoded.segments.iter().filter(|s| !s.is_dwell()).collect();
    assert_eq!(moving.len(), cycle.expanded.len());
    let to_work = chipwise_geom::glam::DMat4::from_cols_array(&std::array::from_fn(|i| {
        job.setup.work_from_part[4 * (i % 4) + i / 4]
    }));
    for (i, (step, reference)) in moving.iter().zip(&cycle.expanded).enumerate() {
        assert_eq!(
            step.interpolation == Interpolation::Tcp,
            !job.machine.rotaries().is_empty()
        );
        let last_leg = cycle
            .expanded
            .get(i + 1)
            .is_none_or(|m| m.source.index != reference.source.index);
        let explicit_rapid = match canned {
            Some("G84") => last_leg && cycle.holes[reference.source.index as usize].retract > 0.0,
            Some("G33.1") => reference.feed == Feed::Rapid,
            _ => false,
        };
        assert_eq!(
            step.cycle.as_deref(),
            if explicit_rapid { None } else { canned }
        );
        assert_eq!(step.is_rapid(), reference.feed == Feed::Rapid);
        match reference.feed {
            Feed::PerMinute(feed) => assert_eq!(step.feed_mm_min, Some(feed)),
            Feed::PerRevolution(pitch) => {
                assert_eq!(step.feed_mm_min, Some(pitch * step.spindle_rpm));
                if canned == Some("G84") {
                    assert_eq!(step.feed_per_rev, Some(pitch));
                }
            }
            Feed::Rapid => {}
        }
        assert_eq!(step.start_rotary(), step.end_rotary());
        for (part, work) in [
            (reference.from, step.start_work),
            (reference.to, step.end_work),
        ] {
            let expected = to_work.transform_point3(Vec3::new(part[0], part[1], part[2]));
            assert!(
                expected.distance(work.into()) < 0.0002,
                "{expected:?}, {work:?}"
            );
        }
    }
    let dwell: Vec<_> = decoded
        .segments
        .iter()
        .filter_map(|s| s.dwell_seconds)
        .collect();
    if let Some(seconds) = cycle.cycle.dwell_s {
        assert_eq!(dwell.len(), 2);
        assert!(dwell.iter().all(|d| (d - seconds).abs() < 0.000001));
        // Every dwell sits between the last feed down and the withdrawal.
        for (i, step) in decoded
            .segments
            .iter()
            .enumerate()
            .filter(|(_, s)| s.is_dwell())
        {
            let prior = &decoded.segments[i - 1];
            let next = &decoded.segments[i + 1];
            assert!(prior.feed_mm_min.is_some());
            assert_eq!(prior.end_work, step.end_work);
            assert_eq!(next.start_work, step.end_work);
        }
    } else {
        let zero_dwell = if canned == Some("G84") {
            vec![0.0, 0.0]
        } else {
            Vec::new()
        };
        assert_eq!(dwell, zero_dwell);
    }
}

#[test]
fn matching_spots_use_one_modal_g81_with_verified_hole_lines() {
    for dialect in DIALECTS {
        for retract in [0., 1.] {
            let job = program_for_machine("xyz", CycleKind::Drill, 0., retract, 2., 1.);
            let post = job.post(dialect, &Options::default());
            let blocks: Vec<_> = post.text.lines().collect();
            let first = blocks
                .iter()
                .position(|line| line.contains(" G81 "))
                .unwrap();
            assert_eq!(post.text.matches(" G81 ").count(), 1);
            assert!(blocks[first + 1].starts_with("X21 Y"), "{}", post.text);
            assert_eq!(blocks[first + 2], "G80");
            check_decode(&job, &post, Some("G81"));
            let altered = super::mutate(&post.text, first + 2, |s| s.replace("X21", "X22"));
            let error = job.verify(dialect, &Options::default(), &altered);
            assert_eq!(error.kind, ErrorKind::Readback);
            assert_eq!(error.line, Some(first + 2));
        }
    }
}

#[test]
fn tcp_cycle_matrix_matches_two_hole_expansions_dwell_pecks_and_retracts() {
    for dialect in DIALECTS {
        for (kind, code) in [
            (CycleKind::Dwell, "G82"),
            (CycleKind::Peck, "G83"),
            (CycleKind::ChipBreak, "G73"),
            (CycleKind::Bore, "G85"),
            (CycleKind::BoreDwell, "G89"),
        ] {
            for angle in [90.0, 30.0] {
                for retract in [0.0, 1.0] {
                    let job = program(kind, angle, retract, 3.5, 1.25);
                    // G89 feeds to the G98 level; lowering feeds up to R and
                    // then rapids to that level. Preserve those separate legs.
                    let canned = angle == 90.0 && (kind != CycleKind::BoreDwell || retract == 0.0);
                    let post = job.post(dialect, &Options::default());
                    let blocks: Vec<_> = post
                        .text
                        .lines()
                        .filter(|line| line.split_ascii_whitespace().any(|word| word == code))
                        .collect();
                    assert_eq!(
                        blocks.len(),
                        if canned { 2 } else { 0 },
                        "{dialect}, {kind:?}, {angle}, {retract}\n{}",
                        post.text
                    );
                    assert!(blocks.iter().all(|b| b.starts_with(if retract == 0.0 {
                        "G18 G99"
                    } else {
                        "G18 G98"
                    })));
                    assert_eq!(post.checks.cycles, usize::from(canned));
                    assert_eq!(post.checks.expanded_cycles, usize::from(!canned));
                    check_decode(&job, &post, canned.then_some(code));
                    if canned && kind == CycleKind::Peck {
                        let kin = job.machine.kinematics(&Setup::default()).unwrap();
                        let parsed = interpret_with_kinematics(
                            &post.text,
                            &post.machine_config,
                            kin.as_ref(),
                            &post.gauge_lengths,
                        );
                        assert!(
                            parsed
                                .segments
                                .iter()
                                .all(|s| s.cycle.as_deref() == Some("G83"))
                        );
                        let sim = decode_with_tools(
                            &post.text,
                            &post.machine_config,
                            kin.as_ref(),
                            &[],
                            None,
                            &post.gauge_lengths,
                        );
                        assert_eq!(sim.moves.len(), parsed.segments.len());
                        assert!(
                            sim.moves
                                .iter()
                                .all(|m| m.interp == chipwise_sim::motion::Interpolation::Tcp)
                        );
                        assert!(
                            sim.findings.iter().all(|f| f.severity != Severity::Error),
                            "{:?}",
                            sim.findings
                        );
                        assert!(
                            sim.moves
                                .iter()
                                .any(|m| (m.to[1] - m.from[1]).abs() > 1.0 && m.to[2] == m.from[2])
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn negative_plane_and_peck_count_rounding_expand() {
    for dialect in DIALECTS {
        let exact = program(CycleKind::Peck, 90.0, 0.0, 2.0, 1.0);
        let posted = exact.post(dialect, &Options::default());
        assert_eq!(posted.checks.cycles, 1, "{dialect}: {}", posted.text);
        check_decode(&exact, &posted, Some("G83"));
        for (kind, angle, depth, peck) in [
            (CycleKind::Dwell, -90.0, 3.5, 1.25),
            (CycleKind::Peck, 90.0, 2.0, 0.99996),
        ] {
            let job = program(kind, angle, 0.0, depth, peck);
            let post = job.post(dialect, &Options::default());
            assert_eq!(
                post.checks.expanded_cycles, 1,
                "{dialect}/{kind:?}/{angle}\n{}",
                post.text
            );
            check_decode(&job, &post, None);
        }
    }
}

#[test]
fn machine_profile_can_disable_canned_cycles_and_keep_the_same_motion() {
    let options = Options::default();
    for (kind, word) in [(CycleKind::Dwell, "G82"), (CycleKind::Peck, "G83")] {
        let mut job = program_for_machine("xyz", kind, 0.0, 1.0, 3.5, 1.25);
        let canned = job.post("linuxcnc-tcp", &options);
        assert_eq!(canned.checks.cycles, 1);
        check_decode(&job, &canned, Some(word));

        let mut machine = job.machine.machine().clone();
        machine
            .additional_fields
            .insert("canned_cycles".into(), false.into());
        job.machine = chipwise_kinematics::MachineModel::from_machine(&machine).unwrap();
        let expanded = job.post("linuxcnc-tcp", &options);
        assert!(!expanded.text.split_ascii_whitespace().any(|w| w == word));
        assert_eq!(expanded.checks.expanded_cycles, 1);
        check_decode(&job, &expanded, None);
    }
}

#[test]
fn linuxcnc_vertical_rigid_tap_replays_both_synchronized_legs() {
    let mut job = program_for_machine("xyz", CycleKind::RigidTap, 0.0, 1.0, 3.5, 1.25);
    let options = Options::default();
    let post = job.post("linuxcnc-tcp", &options);
    assert_eq!(post.checks.cycles, 1);
    assert_eq!(post.checks.expanded_cycles, 0);
    assert_eq!(post.text.matches("G94 G33.1 Z").count(), 2);
    assert_eq!(post.text.matches(" K1\nG80\n").count(), 2);
    assert_eq!(
        post.warnings
            .iter()
            .filter(|warning| warning.contains("reversal overtravel"))
            .count(),
        2
    );
    check_decode(&job, &post, Some("G33.1"));
    let altered = post.text.replacen(" K1\nG80", " K0.9\nG80", 1);
    let error = job.verify("linuxcnc-tcp", &options, &altered);
    assert_eq!(error.kind, ErrorKind::Readback);
    assert!(error.message.contains("feed mode, rate"), "{error}");

    let iso = job.post("iso-tcp", &options);
    assert_eq!(iso.text.matches("G95 F1").count(), 2);
    check_decode(&job, &iso, Some("G84"));

    let mut machine = job.machine.machine().clone();
    machine
        .additional_fields
        .insert("canned_cycles".into(), false.into());
    job.machine = chipwise_kinematics::MachineModel::from_machine(&machine).unwrap();
    let sync = job.post("linuxcnc-tcp", &options);
    assert_eq!(sync.text, post.text);
}

#[test]
fn blended_cut_returns_to_exact_path_before_rigid_tap() {
    let mut job = program_for_machine("xyz", CycleKind::RigidTap, 0.0, 1.0, 3.5, 1.25);
    let cycle_start = job.lowered.moves().next().unwrap().from;
    let mut start = cycle_start;
    start[0] -= 2.0;
    let mut midpoint = start;
    midpoint[0] += 1.0;
    midpoint[1] += 0.25;
    job.setup.start_joints = Some(start);
    // The first move establishes the tool and initial position. The following
    // cut is eligible to blend until the synchronized tapping cycle opens.
    let mut last = midpoint;
    last[0] += 0.5;
    let mut items = vec![
        super::line(start, midpoint),
        super::line(midpoint, last),
        super::line(last, cycle_start),
    ];
    items.append(&mut job.lowered.items);
    job.lowered.items = items;
    let post = job.post(
        "linuxcnc-tcp",
        &Options {
            path_mode: Some(chipwise_post::PathMode::Blend),
            ..Options::default()
        },
    );
    let blend = post.text.find("G64 P").unwrap();
    let tap = post.text.find("G33.1").unwrap();
    assert!(post.text[blend..tap].contains("\nG61\n"));
    assert_eq!(post.decoded_moves[0].blend_mm, 0.0);
    assert_eq!(post.decoded_moves[1].blend_mm, 0.0005);
    assert_eq!(post.decoded_moves[2].blend_mm, 0.0005);
    assert!(
        post.decoded_moves
            .iter()
            .filter(|motion| {
                post.text
                    .lines()
                    .nth(motion.line - 1)
                    .unwrap()
                    .contains("G33.1")
            })
            .all(|motion| motion.blend_mm == 0.0)
    );
    let kin = job.machine.kinematics(&Setup::default()).unwrap();
    let replay = decode_with_tools(
        &post.text,
        &post.machine_config,
        kin.as_ref(),
        &[],
        None,
        &post.gauge_lengths,
    );
    assert_eq!(replay.moves.len(), post.decoded_moves.len());
    assert!(
        replay
            .findings
            .iter()
            .all(|finding| finding.severity != Severity::Error)
    );
}

#[test]
fn iso_g84_replays_and_unsupported_tap_or_fine_bore_has_a_typed_item() {
    for retract in [0.0, 1.0] {
        let aligned = program(CycleKind::RigidTap, 90.0, retract, 3.5, 1.25);
        let post = aligned.post("iso-tcp", &Options::default());
        assert_eq!(post.text.matches("G18 G99 G84").count(), 2);
        assert_eq!(
            // Retracts, not the rotary positioning at the tool change.
            post.text
                .lines()
                .filter(|line| line.starts_with("G0 ") && line.contains(['X', 'Y', 'Z']))
                .count(),
            if retract == 0.0 { 0 } else { 2 }
        );
        check_decode(&aligned, &post, Some("G84"));
    }
    for (dialect, kind, angle, retract) in [
        ("linuxcnc-tcp", CycleKind::RigidTap, 90.0, 0.0),
        ("linuxcnc-tcp", CycleKind::RigidTap, 90.0, 1.0),
        ("linuxcnc-tcp", CycleKind::RigidTap, 30.0, 0.0),
        ("linuxcnc-tcp", CycleKind::RigidTap, 30.0, 1.0),
        ("iso-tcp", CycleKind::RigidTap, 30.0, 0.0),
        ("iso-tcp", CycleKind::RigidTap, 30.0, 1.0),
        ("iso-tcp", CycleKind::FineBore, 90.0, 0.0),
        ("linuxcnc-tcp", CycleKind::FineBore, 30.0, 1.0),
    ] {
        let job = program(kind, angle, retract, 3.5, 1.25);
        let at = job
            .lowered
            .items
            .iter()
            .position(|item| matches!(item, LoweredItem::Cycle(_)))
            .unwrap();
        let error = tcp::post(
            &job.request(),
            tcp::lookup(dialect).unwrap().as_ref(),
            &Options::default(),
        )
        .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Input, "{error}");
        assert_eq!(error.item, Some(at), "{error}");
        assert_eq!(error.operation.as_deref(), Some("fixture-op"), "{error}");
        assert!(error.location.is_some(), "{error}");
        assert!(
            error.message.contains("synchronized or oriented spindle"),
            "{error}"
        );
    }
}

#[test]
fn oblique_drilling_retraces_the_actual_words_in_both_directions() {
    for kind in [
        CycleKind::Drill,
        CycleKind::Dwell,
        CycleKind::Peck,
        CycleKind::ChipBreak,
    ] {
        let job = program(kind, -41.5, 1.731, 4.283, 1.232);
        let kin = job.machine.kinematics(&Setup::default()).unwrap();
        for dialect in DIALECTS {
            let post = job.post(dialect, &Options::default());
            check_decode(&job, &post, None);
            let decoded = interpret_with_kinematics(
                &post.text,
                &post.machine_config,
                kin.as_ref(),
                &post.gauge_lengths,
            );
            let mut cuts = Vec::new();
            let mut r = None;
            let mut lifts = 0;
            let mut entries = 0;
            let mut holes = 0;
            for m in decoded.segments.iter().filter(|s| !s.is_dwell()) {
                let (a, b) = (m.start_work, m.end_work);
                if a[0] != b[0] {
                    // The transfer between the two holes is along X.
                    assert!(r.is_none());
                } else if !m.is_rapid() {
                    cuts.push((a, b));
                } else if r.is_none() {
                    r = Some(b);
                } else if r == Some(a) && b[2] > a[2] {
                    // The leg above R is free travel. The original high
                    // pose need not lie on the controller word grid.
                    holes += 1;
                    r = None;
                    cuts.clear();
                } else if b[2] > a[2] {
                    assert!(cuts.contains(&(b, a)), "{kind:?}\n{}", post.text);
                    lifts += 1;
                } else {
                    assert!(cuts.contains(&(a, b)), "{kind:?}\n{}", post.text);
                    entries += 1;
                }
            }
            assert_eq!(holes, 2);
            assert!(lifts >= 2);
            assert_eq!(entries > 0, kind == CycleKind::Peck);
        }
    }
}
