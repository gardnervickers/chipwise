use std::{fs, process::Command};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use chipwise_gcode::{
    contract::{EventKind, InterpretedProgram, MachineConfig, Plane, Segment},
    linuxcnc::interpret,
};
use chipwise_geom::{
    Point2,
    plane2d::{Containment, OffsetOptions, Region2, Seg2},
};

use crate::common::*;

#[tokio::test]
async fn facing_one_way_climb_preserves_material_side_and_retracts_between_rows() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let id = facing(&initial)["id"].as_str().unwrap();
    let update = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"linking":"oneWay","cutDirection":"climb","stepover":5}}),
            1,
        )
        .await;
    let planned = job.plan(rev(&update)).await;
    let op = op_by_id(&planned, id);
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["params"]["pattern"]["value"], "zigzag");
    assert_params(op, &json!({"linking":"oneWay","cutDirection":"climb"}));

    let paths = get(&job.path("/toolpaths")).await;
    let path = paths["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|path| path["id"] == id)
        .unwrap();
    let segments = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
    let mut previous_y = None;
    let mut retracted = false;
    let mut repositioned = false;
    let mut rows = 0;
    for (kind, segment) in path["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .zip(segments.chunks_exact(24))
    {
        let [x, y, z, next_x, next_y, next_z]: [f32; 6] = std::array::from_fn(|i| {
            f32::from_le_bytes(segment[i * 4..i * 4 + 4].try_into().unwrap())
        });
        if kind == "cut" {
            assert!(next_x < x && next_y == y && next_z == z);
            if let Some(previous_y) = previous_y {
                // Rows advance toward +Y, putting remaining stock to the right
                // of the -X cut for the clockwise spindle.
                assert!(y > previous_y && retracted && repositioned);
            }
            previous_y = Some(y);
            retracted = false;
            repositioned = false;
            rows += 1;
        } else if next_z > z && x == next_x && y == next_y {
            retracted = true;
        } else if retracted && next_z == z && next_x > x {
            repositioned = true;
        }
    }
    assert!(rows >= 3);
}

#[tokio::test]
async fn default_bracket_and_manifold_setup_sheet_heights_match_posted_moves() {
    for sample in ["bracket", "manifold"] {
        let job = Job::sample(sample).await;
        job.plan(1).await;
        job.verify(1).await;
        let post = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
        let post_key = post["postKey"].as_str().unwrap();
        let sheet = get(&job.path(&format!("/setup-sheet.json?post={post_key}"))).await;
        let text_response = request(
            "GET",
            &job.path(&format!("/setup-sheet.txt?post={post_key}")),
            "",
            "",
            None,
        )
        .await;
        let text = String::from_utf8(response_bytes(text_response, StatusCode::OK).await).unwrap();
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let files = post["files"].as_array().unwrap();
        let setups = sheet["setups"].as_array().unwrap();
        assert_eq!(files.len(), 2, "{sample}: {}", post["checks"]);
        assert_eq!(setups.len(), 2, "{sample}");
        for (setup, wcs) in setups.iter().zip(["G54", "G55"]) {
            assert_eq!(setup["wcs"], wcs, "{sample}");
            let file = files
                .iter()
                .find(|file| file["name"] == setup["file"])
                .unwrap();
            let response = request("GET", file["url"].as_str().unwrap(), "", "", None).await;
            let nc = String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap();
            assert_posted_sheet_heights(&nc, setup, &text, &format!("{sample} {wcs}"));
            if sample == "manifold" && wcs == "G55" {
                assert_manifold_flip_stock(&nc, setup, &text);
            }
        }
    }
}

fn assert_manifold_flip_stock(nc: &str, setup: &Value, text: &str) {
    let holding = |label: &str| {
        setup["hold"]
            .as_array()
            .unwrap()
            .iter()
            .find(|fact| fact["label"] == label)
            .unwrap()["value"]
            .as_str()
            .unwrap()
    };
    assert_eq!(holding("Stock on entry"), "104 × 74 × 41 mm");
    assert!(holding("Vise").contains("Stock stands 34.7 mm proud."));
    assert!(text.contains("Stock on entry 104 x 74 x 41 mm"), "{text}");
    assert!(text.contains("Check: Z0 is 34.7 mm above the jaw tops."));
    assert!(nc.contains("(PROGRAM Stock = 104.00 x 74.00 x 41.00 mm)"));
    assert!(nc.contains("(PROGRAM Z0 is 34.7 mm above the jaw tops)"));
}

fn assert_posted_sheet_heights(nc: &str, setup: &Value, text: &str, label: &str) {
    const EPSILON: f64 = 1e-8;
    let lines: Vec<_> = nc.lines().collect();
    let program = interpret(nc, &MachineConfig::default());
    assert!(program.program_ended, "{label}: {:?}", program.diagnostics);
    assert!(
        program
            .segments
            .iter()
            .all(|move_| move_.work_offset == setup["wcs"]),
        "{label}: posted moves must use the setup work offset"
    );
    let changes: Vec<_> = program
        .events
        .iter()
        .filter(|event| event.kind == EventKind::ToolChange)
        .collect();
    let mut prior_end = 0;
    let mut matched_changes = 0;
    let mut checked_facing = false;
    let mut checked_cycle = false;
    for op in setup["ops"].as_array().unwrap() {
        let retract = op["retract_z_mm"].as_f64();
        let Some((start, end)) = op["lines"].as_str().unwrap().split_once('–') else {
            assert!(op["safe_z_after_tool_change_mm"].is_null());
            assert!(op["clearance_z_mm"].is_null());
            assert!(retract.is_none());
            continue;
        };
        let (start, end): (usize, usize) = (start.parse().unwrap(), end.parse().unwrap());
        let change = changes
            .iter()
            .find(|event| (prior_end + 1..=end).contains(&event.line));
        let safe_z = change.map(|event| {
            matched_changes += 1;
            // M6 can change the current XY. The program establishes Z in its
            // own block before commanding its first lateral move.
            let (lift, height) = lines[event.line..end]
                .iter()
                .enumerate()
                .find_map(|(offset, line)| {
                    line.strip_prefix("G0 Z")
                        .and_then(|z| z.parse::<f64>().ok())
                        .map(|z| (event.line + offset + 1, z))
                })
                .expect("work Z block after M6");
            assert!(lines[lift].starts_with("G0 X") && !lines[lift].contains('Z'));
            assert!(lift + 1 < start, "{label}: {op}");
            assert!(
                program.segments.iter().all(|segment| {
                    segment.line <= event.line || segment.line >= lift || segment.is_dwell()
                }),
                "{label}: motion before post-M6 work Z positioning"
            );
            height
        });

        let motions = || {
            program
                .segments
                .iter()
                .filter(|move_| (start..=end).contains(&move_.line))
        };
        if matches!(
            op["name"].as_str(),
            Some("Mill 6 mm slot" | "Mill 12 mm slot")
        ) {
            for motion in motions() {
                let mode = program
                    .events
                    .iter()
                    .rev()
                    .find(|event| event.kind == EventKind::PathControl && event.line <= motion.line)
                    .expect("posted slot path control");
                if motion.is_rapid()
                    || motion.arc.is_some()
                    || (motion.end_work[2] - motion.start_work[2]).abs() > EPSILON
                {
                    assert_eq!(
                        mode.code.as_deref(),
                        Some("G61"),
                        "{label}: line {}",
                        motion.line
                    );
                } else if mode.code.as_deref() == Some("G64") {
                    assert!(
                        mode.path_tolerance_mm
                            .is_some_and(|p| p > 0.0 && p <= 0.005)
                    );
                    assert_eq!(mode.naive_cam_tolerance_mm, Some(0.0));
                }
            }
        }
        let clearance = motions()
            .filter(|move_| {
                move_.is_rapid()
                    && move_.start_work[..2] != move_.end_work[..2]
                    && (move_.start_work[2] - move_.end_work[2]).abs() < EPSILON
            })
            .map(|move_| move_.end_work[2])
            .reduce(f64::max);
        let upward = || motions().filter(|move_| move_.end_work[2] - move_.start_work[2] > EPSILON);
        if let Some(retract_z) = retract {
            assert!(
                upward().any(|move_| (move_.end_work[2] - retract_z).abs() < EPSILON),
                "{label}: No posted retract reaches Z{retract_z} for {op}",
            );
        }
        let expected_retract = if op["name"] == "Face stock" {
            // The final facing move withdraws from the work at feed.
            let end_move = upward().find(|move_| move_.line == end).unwrap();
            checked_facing = true;
            Some(end_move.end_work[2])
        } else if let Some(cycle_return) = upward()
            .filter(|move_| matches!(move_.cycle.as_deref(), Some("G81" | "G83")))
            .map(|move_| move_.end_work[2])
            .reduce(f64::max)
            .filter(|_| safe_z.is_some())
        {
            // A canned drill cycle started after M6 has no intervening
            // same-tool retract from a prior operation to compare against.
            checked_cycle = true;
            Some(cycle_return)
        } else {
            retract
        };

        for (field, heading, expected) in [
            (
                "safe_z_after_tool_change_mm",
                "Safe Z after tool change",
                safe_z,
            ),
            ("clearance_z_mm", "Highest clearance Z", clearance),
            ("retract_z_mm", "Highest retract Z", expected_retract),
        ] {
            let reported = op[field].as_f64();
            assert!(
                match (reported, expected) {
                    (Some(actual), Some(expected)) => (actual - expected).abs() < EPSILON,
                    _ => reported == expected,
                },
                "{label}: {field} should be {expected:?} for {op}",
            );
            if let Some(z) = reported {
                assert!(
                    text.contains(&format!("{heading} {z} mm")),
                    "{label}: {heading} {z}"
                );
            }
        }
        prior_end = end;
    }
    assert!(
        !changes.is_empty() && matched_changes == changes.len(),
        "{label}"
    );
    assert!(checked_facing, "{label}: expected a facing retract");
    if setup["wcs"] == "G54" {
        assert!(checked_cycle, "{label}: expected a canned drill retract");
    }
}

#[tokio::test]
async fn delrin_samples_post_one_full_depth_springless_finish_above_minimum_chip() {
    for (name, depth, step) in [
        (
            "manifold.step",
            34.7,
            include_bytes!("../../../../cam/samples/manifold.step").as_slice(),
        ),
        (
            "mold.step",
            30.0,
            include_bytes!("../../../../cam/samples/mold.step").as_slice(),
        ),
    ] {
        // Keep the material change out of the other sample tests' shared
        // operation cache by importing the same geometry with its own digest.
        let _sample_permit = ACTIVE_SAMPLES.acquire().await.unwrap();
        let mut step = step.to_vec();
        step.push(b'\n');
        let job = Job::upload_step(name, &step).await;
        job.plan(1).await;
        let plan = job.settings(json!({"material":"acetal"}), 1).await;
        assert_no_rubbing(name, &plan);
        assert_eq!(plan["settings"]["prefs"]["plasticFinish"], true, "{name}");
        let profile = ops(&plan)
            .find(|op| op["name"] == "Mill outside profile")
            .unwrap();
        assert_eq!(profile["status"], "generated", "{name}: {profile}");
        assert_eq!(profile["params"]["springPasses"]["value"], 0, "{name}");
        let finish = &profile["readouts"]["contourPasses"]["finishing"];
        let stepdown = finish["stepdownMm"].as_f64().unwrap();
        assert!((stepdown - depth).abs() < 1e-6, "{name}: {finish}");
        let finish_feed = finish["feedMmMin"].as_f64().unwrap();
        let radial_stock = profile["params"]["stepover"]["value"].as_f64().unwrap();
        assert_eq!(radial_stock, 0.3, "{name}");
        assert!(
            !profile["calculationNotes"].to_string().contains("may rub"),
            "{name}"
        );

        let posted =
            json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
        assert!(
            posted["checks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|check| check["status"] == "pass")
        );
        let section = posted["sections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|section| section["op"] == profile["id"])
            .unwrap();
        let speeds = section["spindleSpeedsRpm"].as_array().unwrap();
        assert_eq!(speeds.len(), 1, "{name}: {section}");
        let rpm = speeds[0].as_f64().unwrap();
        let tool = plan["toolLibrary"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == profile["toolId"])
            .unwrap();
        let diameter = tool["diameter"].as_f64().unwrap();
        let flutes = tool["flutes"].as_f64().unwrap();
        let file = posted["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["name"] == section["file"])
            .unwrap();
        let bytes = response_bytes(
            request(
                "GET",
                file["url"].as_str().unwrap(),
                "",
                Body::empty(),
                None,
            )
            .await,
            StatusCode::OK,
        )
        .await;
        let start = section["startLine"].as_u64().unwrap() as usize;
        let end = section["endLine"].as_u64().unwrap() as usize;
        let program = std::str::from_utf8(&bytes).unwrap();
        let mut previous_tip = None;
        for line in program.lines() {
            let code = line.split('(').next().unwrap();
            let words = code.split_whitespace();
            assert!(
                words
                    .clone()
                    .all(|word| !matches!(word, "G4" | "G82" | "G89")),
                "{name}: {line}"
            );
            assert!(
                words
                    .filter_map(|word| word.strip_prefix('F')?.parse::<f64>().ok())
                    .all(|feed| feed > 0.0),
                "{name}: {line}"
            );
            if code
                .split_whitespace()
                .any(|word| matches!(word, "G81" | "G83"))
            {
                assert!(
                    !code.split_whitespace().any(|word| word.starts_with('P')),
                    "{line}"
                );
            }
            let motion = code
                .split_whitespace()
                .find(|word| matches!(*word, "G0" | "G1" | "G2" | "G3"));
            if let Some(motion) = motion {
                let tip = ['X', 'Y', 'Z'].map(|axis| {
                    code.split_whitespace()
                        .find_map(|word| word.strip_prefix(axis)?.parse::<f64>().ok())
                });
                if let [Some(x), Some(y), Some(z)] = tip {
                    if motion == "G1" {
                        assert_ne!(previous_tip, Some([x, y, z]), "{name}: {line}");
                    }
                    previous_tip = Some([x, y, z]);
                } else {
                    previous_tip = None;
                }
            } else if code
                .split_whitespace()
                .any(|word| matches!(word, "M6" | "G28" | "G80" | "G81" | "G83"))
            {
                previous_tip = None;
            }
        }
        let mut finish_moves = 0;
        let factor = (1.0 - (1.0 - 2.0 * radial_stock / diameter).powi(2)).sqrt();
        let mut min_chip = f64::INFINITY;
        for line in program.lines().skip(start - 1).take(end - start + 1) {
            let word = |prefix| {
                line.split_whitespace()
                    .find_map(|word| word.strip_prefix(prefix)?.parse::<f64>().ok())
            };
            if let Some(feed) = word('F').filter(|feed| (feed - finish_feed).abs() < 1e-5) {
                assert!((word('Z').unwrap() + depth).abs() < 1e-6, "{name}: {line}");
                let max_chip = feed / (rpm * flutes) * factor;
                // Acetal carbide wall-finishing profile minimum is 0.0044 × diameter.
                assert!(max_chip >= 0.0044 * diameter, "{name}: {max_chip:.8} mm");
                min_chip = min_chip.min(max_chip);
                finish_moves += 1;
            }
        }
        // Each rectangular sample has four straight sides and four corner arcs.
        assert_eq!(finish_moves, 8, "{name}: expected one finish loop");
        eprintln!(
            "{name} Delrin: Z−{depth:.1} mm, one finish circuit, {min_chip:.4} mm chip versus {:.4} mm minimum",
            0.0044 * diameter
        );

        if name == "mold.step" {
            let id = profile["id"].as_str().unwrap();
            let edited = job
                .edit(
                    "PATCH",
                    &format!("/ops/{id}"),
                    json!({"params":{"feed":finish_feed / 100.0, "springPasses":1}}),
                    rev(&plan),
                )
                .await;
            assert_eq!(edited["op"]["status"], "generated", "{}", edited["op"]);
            let rubbing = edited["job"]["readiness"]["notes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|note| note["kind"] == "rubbing")
                .expect("rubbing readiness group");
            let notes: Vec<_> = rubbing["targets"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|target| target["op"] == id)
                .filter_map(|target| target["text"].as_str())
                .collect();
            assert!(
                notes
                    .iter()
                    .any(|note| note.starts_with("Actual maximum chip thickness ")),
                "{notes:?}"
            );
            assert!(
                notes
                    .iter()
                    .any(|note| note.contains("0.0000 mm nominal chip thickness")),
                "{notes:?}"
            );
        }
    }
}

#[tokio::test]
async fn mold_default_job_posts_flats_without_cross_finishing_the_top_land() {
    let job = Job::sample("mold").await;
    let plan = job.plan(1).await;
    let top = &plan["setups"][0];
    let operation = |name| {
        top["ops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["name"] == name)
            .unwrap()
    };
    let top_finish = operation("Finish top face Z-1");
    let floor_finish = operation("Finish floor Z-13");
    let cross_finish = operation("Cross finish surface");
    assert_eq!(top_finish["status"], "generated", "{top_finish}");
    assert_eq!(floor_finish["status"], "generated", "{floor_finish}");
    assert_eq!(cross_finish["status"], "generated", "{cross_finish}");
    assert_eq!(top_finish["params"]["linking"]["value"], "oneWay");
    assert_eq!(floor_finish["params"]["linking"]["value"], "zigzag");

    let post_top = async |revision| {
        let posted = json_request(
            "POST",
            &job.path("/post"),
            json!({}),
            Some(revision),
            StatusCode::OK,
        )
        .await;
        assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
        let url = posted["files"][0]["url"].as_str().unwrap();
        let bytes = response_bytes(
            request("GET", url, "", Body::empty(), None).await,
            StatusCode::OK,
        )
        .await;
        let program = interpret(
            std::str::from_utf8(&bytes).unwrap(),
            &MachineConfig::default(),
        );
        (posted, program)
    };
    let (posted, program) = post_top(rev(&plan)).await;
    let feed_moves = |op: &Value| posted_feed_moves(&posted, &program, op["id"].as_str().unwrap());
    const TOL: f64 = 0.005;
    assert_posted_mold_floor(feed_moves(top_finish), -1.0, TOL, true);
    assert_posted_mold_floor(feed_moves(floor_finish), -13.0, TOL, false);

    let land = mold_top_land(top, TOL);
    let mut cross_distance_below_land = 0.0;
    for segment in feed_moves(cross_finish) {
        let [x0, y0, z0] = segment.start_work;
        let [x1, y1, z1] = segment.end_work;
        if z0.max(z1) < -1.0 - TOL {
            cross_distance_below_land += (x1 - x0).hypot(y1 - y0);
        }
        if z0.min(z1) > -1.0 + TOL || z0.max(z1) < -1.0 - TOL {
            continue;
        }
        assert!(segment.spline.is_none(), "{segment:?}");
        let start = Point2::new(x0, y0);
        let end = Point2::new(x1, y1);
        let (lo, hi) = if z0 == z1 {
            (0.0, 1.0)
        } else {
            let a = (-1.0 - TOL - z0) / (z1 - z0);
            let b = (-1.0 + TOL - z0) / (z1 - z0);
            (a.min(b).max(0.0), a.max(b).min(1.0))
        };
        let crosses_land = |motion: Seg2| {
            if motion.from().distance(motion.to()) < 1e-8 {
                land.contains(motion.from(), 0.0) == Containment::Inside
            } else {
                !land.segment_intervals(motion).unwrap().is_empty()
            }
        };
        let intersects = if let Some(arc) = &segment.arc {
            assert_eq!(arc.plane, Plane::Xy, "{segment:?}");
            let center = Point2::new(arc.center_work[0], arc.center_work[1]);
            let point =
                |t| center + (start - center).rotate(Point2::from_angle(arc.sweep_radians * t));
            // Seg2 arcs represent at most one revolution. Split any
            // multi-turn helix remaining inside the Z band before testing it.
            let pieces = (arc.sweep_radians.abs() * (hi - lo) / std::f64::consts::PI)
                .ceil()
                .max(1.0) as u32;
            let t = |index| lo + (hi - lo) * f64::from(index) / f64::from(pieces);
            (0..pieces).any(|index| {
                crosses_land(Seg2::Arc {
                    from: point(t(index)),
                    to: point(t(index + 1)),
                    center,
                    ccw: arc.sweep_radians > 0.0,
                })
            })
        } else {
            crosses_land(Seg2::Line {
                from: start.lerp(end, lo),
                to: start.lerp(end, hi),
            })
        };
        assert!(!intersects, "{segment:?}");
    }
    assert!(
        cross_distance_below_land > 100.0,
        "{cross_distance_below_land} mm"
    );

    let id = floor_finish["id"].as_str().unwrap();
    let update = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"linking":"oneWay"}}),
            rev(&plan),
        )
        .await;
    let explicit = job.plan(rev(&update)).await;
    let floor = op_by_id(&explicit, id);
    assert_params(floor, &json!({"linking":"oneWay"}));
    if floor["status"] == "generated" {
        let (posted, program) = post_top(rev(&explicit)).await;
        assert_posted_mold_floor(posted_feed_moves(&posted, &program, id), -13.0, TOL, true);
    } else {
        assert!(
            matches!(floor["status"].as_str(), Some("disabled" | "refused")),
            "{floor}"
        );
        let reason = floor["reason"].as_str().unwrap();
        assert!(
            reason.contains("Rough this area first") || reason.contains("One-way finishing needs"),
            "{floor}"
        );
    }
}

fn posted_feed_moves<'a>(
    posted: &Value,
    program: &'a InterpretedProgram,
    id: &str,
) -> impl Iterator<Item = &'a Segment> + use<'a> {
    let section = posted["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["op"] == id)
        .unwrap_or_else(|| panic!("Missing posted section for {id}"));
    let start = section["startLine"].as_u64().unwrap() as usize;
    let end = section["endLine"].as_u64().unwrap() as usize;
    program
        .segments
        .iter()
        .filter(move |segment| (start..=end).contains(&segment.line) && segment.is_feed())
}

fn assert_posted_mold_floor<'a>(
    feeds: impl Iterator<Item = &'a Segment>,
    depth: f64,
    tolerance: f64,
    one_way: bool,
) {
    let mut rows_at_depth = 0;
    for segment in feeds {
        let [x0, y0, z0] = segment.start_work;
        let [x1, y1, z1] = segment.end_work;
        let lateral = (x1 - x0).abs() > tolerance || (y1 - y0).abs() > tolerance;
        if z0.min(z1) <= depth + 1.0 && (lateral || segment.arc.is_some()) {
            if one_way {
                assert!(
                    x1 < x0
                        && (y1 - y0).abs() < tolerance
                        && segment.arc.is_none()
                        && segment.spline.is_none(),
                    "{segment:?}"
                );
            }
            rows_at_depth +=
                usize::from((z0 - depth).abs() < tolerance && (z1 - depth).abs() < tolerance);
        }
    }
    assert!(rows_at_depth > 0, "No posted rows at Z{depth}");
}

fn mold_top_land(setup: &Value, tolerance: f64) -> Region2 {
    let part =
        chipwise_cam::analyse_step(include_bytes!("../../../../cam/samples/mold.step")).unwrap();
    let origin: [f64; 3] = serde_json::from_value(setup["frame"]["originModel"].clone()).unwrap();
    assert_eq!(
        setup["frame"]["rotation"],
        json!([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]])
    );
    let positions: Vec<f64> = serde_json::from_value(part.mesh["positions"].clone()).unwrap();
    let indices: Vec<usize> = serde_json::from_value(part.mesh["indices"].clone()).unwrap();
    let vertices = positions.as_chunks::<3>().0;
    let triangles = indices.as_chunks::<3>().0.iter().filter_map(|indices| {
        let points = indices.map(|index| vertices[index]);
        points
            .iter()
            .all(|p| (p[2] - origin[2] + 1.0).abs() < tolerance)
            .then(|| points.map(|p| Point2::new(p[0] - origin[0], p[1] - origin[1])))
    });
    let land = Region2::from_projected_triangles(triangles, tolerance)
        .unwrap()
        .offset(-tolerance, OffsetOptions::default())
        .unwrap()
        .region;
    assert!(land.area() > 1000.0);
    land
}

#[tokio::test]
async fn mold_default_holding_tabs_post_and_retain_four_bridges() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let plan = job
        .settings(
            json!({"material":"acetal","coolant":"off","workholding":"plate",
                   "post":"linuxcnc","prefs":{"plasticFinish":true}}),
            rev(&initial),
        )
        .await;
    let profile = ops(&plan)
        .find(|op| op["name"] == "Mill outside profile")
        .expect("generated mold profile");
    assert_eq!(profile["status"], "generated", "{profile}");
    assert_eq!(profile["params"]["floorZ"]["value"], -35.5);
    let id = profile["id"].as_str().unwrap();
    let route = format!("/ops/{id}");
    let update = job
        .edit(
            "PATCH",
            &route,
            json!({"params":{"holdingTabs":true}}),
            rev(&plan),
        )
        .await;
    let current = rev(&update);
    let plan = job.plan(current).await;
    let profile = op_by_id(&plan, id);
    assert_eq!(profile["status"], "generated", "{profile}");
    assert_eq!(profile["params"]["floorZ"]["value"], -37.0);
    assert_params(
        profile,
        &json!({"holdingTabs":true,"tabCount":4,"tabWidth":3,"tabHeight":1}),
    );

    job.verify(current).await;
    let posted = json_request(
        "POST",
        &job.path("/post"),
        json!({}),
        Some(current),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    assert!(posted["files"][0]["url"].is_string(), "{posted}");
    assert!(
        posted["sections"]
            .as_array()
            .unwrap()
            .iter()
            .any(|section| section["op"] == id)
    );
    let sheet = request(
        "GET",
        &job.path(&format!(
            "/setup-sheet.txt?post={}",
            posted["postKey"].as_str().unwrap()
        )),
        "",
        Body::empty(),
        None,
    )
    .await;
    let sheet = String::from_utf8(response_bytes(sheet, StatusCode::OK).await).unwrap();
    assert!(
        sheet
            .lines()
            .any(|line| line.contains("Retention") && line.contains("4 tabs 3.0 x 1.0 mm")),
        "{sheet}"
    );

    let sim = get(&job.path(&format!("/sim?rev={current}&resolution=256"))).await;
    assert_eq!(sim["summary"]["collisions"], 0);
    assert_eq!(sim["summary"]["gougeMaxMm"], 0.0);
    let volume = &sim["volume"];
    let response = request(
        "GET",
        volume["url"].as_str().unwrap(),
        "",
        Body::empty(),
        None,
    )
    .await;
    let bytes = response_bytes(response, StatusCode::OK).await;
    let dims: [usize; 3] = serde_json::from_value(volume["dims"].clone()).unwrap();
    let min: [f64; 3] = serde_json::from_value(volume["min"].clone()).unwrap();
    let max: [f64; 3] = serde_json::from_value(volume["max"].clone()).unwrap();
    let removal = |point: [f64; 3]| {
        let [x, y, z] = std::array::from_fn(|axis| {
            let fraction = (point[axis] - min[axis]) / (max[axis] - min[axis]);
            assert!((0.0..1.0).contains(&fraction), "{point:?}");
            (fraction * dims[axis] as f64).floor() as usize
        });
        let offset = 2 * (x + dims[0] * (y + dims[1] * z));
        u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
    };
    let cut = |point| {
        assert!(
            (1..u16::MAX).contains(&removal(point)),
            "expected a cut at {point:?}"
        );
    };
    // The four evenly spaced centers on the 12 mm cutter path project to
    // these positions in the 2 mm band of blank around the part.
    for [x, y] in [[54.2, 83.0], [113.0, 44.8], [59.8, 1.0], [1.0, 39.2]] {
        assert_eq!(
            removal([x, y, -36.5]),
            u16::MAX,
            "missing tab near [{x}, {y}]"
        );
        cut([x, y, -35.5]);
    }
    for [x, y] in [[35.0, 83.0], [113.0, 25.0], [39.0, 1.0], [1.0, 59.0]] {
        cut([x, y, -36.5]);
    }

    let update = job
        .edit("PATCH", &route, json!({"params":{"floorZ":-36.0}}), current)
        .await;
    let plan = job.plan(rev(&update)).await;
    let refusal = &op_by_id(&plan, id)["refusal"];
    assert_eq!(refusal["code"], "tab_setup", "{refusal}");
    assert!(
        refusal["detail"]
            .as_str()
            .unwrap()
            .contains("continuous web")
    );
    assert!(refusal["detail"].as_str().unwrap().contains("Z -37.000 mm"));

    let update = job
        .edit(
            "PATCH",
            &route,
            json!({"reset":["floorZ","tabCount"],"params":{"tabPlacement":"typed","tabPositions":[[50,82],[57,42]]}}),
            rev(&plan),
        )
        .await;
    let plan = job.plan(rev(&update)).await;
    let refusal = &op_by_id(&plan, id)["refusal"];
    assert_eq!(refusal["code"], "tab_placement", "{refusal}");
    assert!(refusal["detail"].as_str().unwrap().contains("Tab 2"));
    assert!(refusal["detail"].as_str().unwrap().contains("too far"));
    assert_eq!(
        refusal["at"],
        json!({"frame":"setup","xyz":[57.0,42.0,-37.0]})
    );
}

#[tokio::test]
async fn playback_and_cycle_times_reconcile_for_each_operation_and_setup() {
    let job = Job::sample("mold").await;
    job.verify(1).await;
    let snapshot = job.plan(1).await;
    let setup = &snapshot["setups"][0];
    let manifest = get(&job.path(&format!(
        "/sim?rev=1&setup={}&resolution=32",
        setup["id"].as_str().unwrap()
    )))
    .await;
    let operations = manifest["ops"].as_array().unwrap();
    assert!(operations.len() > 1);
    let mut tool_changes = 0.;
    for path in operations {
        let op = op_by_id(&snapshot, path["id"].as_str().unwrap());
        let playback = path["t1"].as_f64().unwrap() - path["t0"].as_f64().unwrap();
        // Playback replays the posted NC, whose coordinates and arcs are
        // rounded to the controller's precision: within 0.01% of the plan.
        assert!(
            (op["playbackTime"].as_f64().unwrap() - playback).abs() < 1e-4 * playback.max(1.),
            "{} {} {playback}",
            op["id"],
            op["playbackTime"]
        );
        let change = op["timeBreakdown"]["toolChange"].as_f64().unwrap();
        let cycle = op["time"].as_f64().unwrap();
        assert!((playback + change - cycle).abs() < 0.01, "{op}");
        tool_changes += change;
    }
    assert!(tool_changes > 0.);
    assert_eq!(setup["toolChangeTime"], tool_changes);
    let total = manifest["total"].as_f64().unwrap();
    assert!((setup["playbackTime"].as_f64().unwrap() - total).abs() < 1e-4 * total);
    // The setup's time sums planned operation times; playback sums posted
    // ones, so the rounding allowed per operation adds up here.
    assert!(
        (total + tool_changes - setup["time"].as_f64().unwrap()).abs() < 0.01 + 1e-4 * total,
        "{total} + {tool_changes} against {}",
        setup["time"]
    );
}

#[tokio::test]
async fn mold_cross_finish_displays_outside_entries_as_leads() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let mut saved = get(&job.path("/file")).await;
    // Exercise the outside approach before the neighboring flats and their
    // rest roughing clear the entry stock.
    let floor_kind = chipwise_cam::spec::spec(chipwise_cam::spec::targets::FLAT_FINISH)
        .unwrap()
        .client_kinds[0]
        .id;
    for floor in ops(&initial).filter(|op| op["kind"] == floor_kind) {
        let id = floor["id"].as_str().unwrap();
        let operation = saved["engine"]["operations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|op| op["id"] == id)
            .unwrap();
        operation["enabled"] = json!(false);
        saved["ops"][id]["enabledEdited"] = json!(true);
    }
    let restored = job.edit("PUT", "/file", saved, rev(&initial)).await;
    let initial = job.plan(rev(&restored)).await;
    let finish = ops(&initial)
        .find(|op| op["name"] == "Cross finish surface")
        .unwrap();
    let id = finish["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"containment":{"minX":5,"maxX":50,"minY":5,"maxY":70}}}),
            rev(&initial),
        )
        .await;
    assert_eq!(edit["op"]["status"], "generated", "{}", edit["op"]);
    let revision = rev(&edit);
    let updated = job.plan(revision).await;
    let finish = op_by_id(&updated, id);
    let paths = get(&job.path(&format!("/toolpaths?ops={}&rev={revision}", finish["n"]))).await;
    let path = &paths["ops"][0];
    assert_eq!(path["id"], id);
    let segments = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
    let kinds = path["kinds"].as_array().unwrap();
    assert_eq!(segments.len(), kinds.len() * 24);
    let mut entries = 0;
    let mut lead_ends = Vec::new();
    for (segment, kind) in segments.chunks_exact(24).zip(kinds) {
        let [x0, y0, _, x1, y1, _] = std::array::from_fn(|i| {
            f32::from_le_bytes(segment[4 * i..4 * i + 4].try_into().unwrap())
        });
        if y0 > 70.0 && y1 == 70.0 {
            assert_eq!(kind, "lead");
            entries += 1;
        }
        if kind == "lead" && lead_ends.len() < 5 {
            lead_ends.push(([x0, y0], [x1, y1]));
        }
        if kind == "cut" {
            assert!([x0, x1].iter().all(|x| (5.0..=50.0).contains(x)));
            assert!([y0, y1].iter().all(|y| (5.0..=70.0).contains(y)));
        }
    }
    assert!(
        entries > 0,
        "expected an outside lead into Y70: {lead_ends:?}"
    );
    assert!(kinds.iter().any(|kind| kind == "cut"));
}

#[tokio::test]
async fn setup_sheet_names_work_frame_and_planned_operations() {
    let (job, snapshot) = bracket().await;
    let snapshot = job
        .settings(
            json!({
                "wcs":"G55", "origin":{"x":"min","y":"min","z":"stockTop"},
                "coolant":"mist"
            }),
            rev(&snapshot),
        )
        .await;
    let face = ops(&snapshot)
        .find(|operation| operation["kind"] == "facing")
        .expect("planned facing operation");
    let id = face["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"name":"Level stock"}),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&edit)).await;
    assert_eq!(snapshot["programEmpty"], false);
    let touch_off = "Z0 = stock top, X0 Y0 = front-left corner of stock";
    let rendered = request(
        "GET",
        &job.path("/setup-sheet.txt"),
        "text/plain",
        Body::empty(),
        None,
    )
    .await;
    let sheet = String::from_utf8(response_bytes(rendered, StatusCode::OK).await).unwrap();
    for expected in [
        touch_off,
        "G55",
        "124 x 84 x 27 mm",
        "Aluminum (6061)",
        "Mist (M7)",
        "Level stock",
    ] {
        assert!(sheet.contains(expected), "setup sheet missing {expected}");
    }
}

#[test]
fn cli_post_refuses_operations_without_a_strategy() {
    let directory = tempfile::tempdir().unwrap();
    let step = directory.path().join("cube.step");
    let job_file = directory.path().join("cube.json");
    let program = directory.path().join("cube.ngc");
    fs::write(&step, CUBE).unwrap();
    let part = chipwise_cam::analyse_step(CUBE).unwrap();
    let mut job = chipwise_cam::plan(&part, chipwise_cam::Job::default())
        .unwrap()
        .job;
    job.operations.push(chipwise_cam::Operation {
        id: "3c1275d1-1008-407e-ba03-abb216640731".into(),
        setup: job.setups[0].id.clone(),
        kind: "test_unknown_operation".into(),
        targets: Some(Default::default()),
        ..Default::default()
    });
    fs::write(&job_file, serde_json::to_vec(&job).unwrap()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_chipwise-cam"))
        .arg("post")
        .arg(step)
        .arg("--job")
        .arg(job_file)
        .arg("--out")
        .arg(&program)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("has no strategy yet"));
    assert!(!program.exists());
}

/// Post the saved job through the web workbench and the CLI library entry
/// and require one decision: the same blocked reasons, or the same NC.
async fn assert_web_and_cli_release_agree(job: &Job, revision: u64) -> Value {
    let report = job.verify(revision).await;
    // Post as the workbench does: its program number, file name and the
    // post's option defaults.
    let snapshot = get(&job.route).await;
    let post = snapshot["settings"]["post"].as_str().unwrap_or("linuxcnc");
    let posts = get("/api/posts").await;
    let defaults: serde_json::Map<String, Value> = posts
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == post)
        .and_then(|entry| entry["optionsSchema"]["properties"].as_object())
        .into_iter()
        .flatten()
        .filter(|(_, property)| !property["default"].is_null())
        .map(|(key, property)| (key.clone(), property["default"].clone()))
        .collect();
    let web = json_request(
        "POST",
        &job.path("/post"),
        json!({"programNumber":"O1001", "fileName":"test-cube", "split":"perSetup",
            "post":post, "options":defaults}),
        Some(revision),
        StatusCode::OK,
    )
    .await;
    // Each released file is the program the replay checked.
    for file in web["files"].as_array().unwrap() {
        let setup = file["setup"].as_str().unwrap();
        assert_eq!(
            report["programs"][setup], file["programIdentity"],
            "{setup}: {}",
            web["export"]
        );
    }
    let saved = serde_json::to_vec(&get(&job.path("/file")).await).unwrap();
    let part = chipwise_cam::analyse_step(CUBE).unwrap();
    let cli = chipwise_cam_server::post_job_file_for_part(&part, "test-cube.step", &saved, None);
    let export = &web["export"];
    if export["eligible"] == true {
        let cli = cli.unwrap_or_else(|error| panic!("CLI blocked what the web posted: {error}"));
        let names: Vec<_> = cli.files.iter().map(|file| file.name.as_str()).collect();
        let web_names: Vec<_> = web["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, web_names);
        for file in &cli.files {
            let response = request(
                "GET",
                &job.path(&format!(
                    "/posted/{}/{}",
                    web["postKey"].as_str().unwrap(),
                    file.name
                )),
                "application/json",
                Vec::new(),
                None,
            )
            .await;
            let text = response_bytes(response, StatusCode::OK).await;
            assert_eq!(file.text, String::from_utf8(text).unwrap(), "{}", file.name);
        }
    } else {
        let error = match cli {
            Ok(_) => panic!("CLI posted what the web blocked: {export}"),
            Err(error) => error,
        };
        let reasons = export["blockedReasons"].as_array().unwrap();
        assert!(!reasons.is_empty(), "{export}");
        for reason in reasons {
            assert!(
                error.contains(reason.as_str().unwrap()),
                "CLI error lacks {reason}: {error}"
            );
        }
    }
    web
}

#[tokio::test]
async fn web_and_cli_export_share_one_release_decision() {
    let job = Job::cube().await;
    job.plan(1).await;
    let posted = assert_web_and_cli_release_agree(&job, 1).await;
    assert_eq!(posted["export"]["eligible"], true, "{}", posted["export"]);
}

#[tokio::test]
async fn export_refuses_a_program_verification_did_not_replay() {
    let job = Job::cube().await;
    job.plan(1).await;
    job.verify(1).await;
    // Finer coordinates make a different program from the one replayed.
    let posted = json_request(
        "POST",
        &job.path("/post"),
        json!({"options": {"linear_decimals": 5}}),
        Some(1),
        StatusCode::OK,
    )
    .await;
    let export = &posted["export"];
    assert_eq!(export["eligible"], false, "{export}");
    assert_eq!(export["canPostAnyway"], false, "{export}");
    assert!(
        export["mustResolveReasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason
                .as_str()
                .unwrap()
                .contains("differs from the one verification replayed")),
        "{export}"
    );
}

/// What only the server shows about a posted program, on the smallest job.
#[tokio::test]
async fn a_posted_cube_reports_each_sections_spindle_speed_and_path_control() {
    let job = Job::cube().await;
    let plan = job.plan(1).await;
    let sheet = |job: &Job| {
        let path = job.path("/setup-sheet.txt");
        async move {
            let response = request("GET", &path, "", Body::empty(), None).await;
            String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap()
        }
    };

    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    assert!(posted["files"][0]["cycleTimeJerkS"].is_number(), "{posted}");
    let sections = posted["sections"].as_array().unwrap();
    assert_eq!(
        sections.len(),
        ops(&plan).filter(|op| op["enabled"] == true).count()
    );
    let mut blended = 0;
    for section in sections {
        let op = op_by_id(&plan, section["op"].as_str().unwrap());
        let speeds = section["spindleSpeedsRpm"].as_array().unwrap();
        assert_eq!(speeds.len(), 1, "{section}");
        // A contour's program can run below the finishing speed it displays.
        if op["kind"] != "contour" {
            // The inspector displays RPM rounded to a whole number.
            assert_eq!(
                speeds[0].as_f64().unwrap().round(),
                op["params"]["rpm"]["value"].as_f64().unwrap(),
                "{section}"
            );
        }
        // Blending takes half the post share of the default 0.1 mm finish tolerance.
        let control = &section["pathControl"];
        if control["mode"] == "G64" {
            assert_eq!(
                control,
                &json!({"mode":"G64","toleranceMm":0.005}),
                "{section}"
            );
            blended += 1;
        } else {
            assert_eq!(control, &json!({"mode":"G61"}), "{section}");
            assert_ne!(
                op["kind"], "adaptive",
                "roughing clear of the part blends: {section}"
            );
        }
    }
    assert!(blended > 0, "{posted}");
    // The speeds differ between operations, so a match above is that operation's own.
    let mut distinct: Vec<_> = sections
        .iter()
        .map(|section| section["spindleSpeedsRpm"][0].as_f64().unwrap().round() as i64)
        .collect();
    distinct.sort_unstable();
    distinct.dedup();
    assert!(distinct.len() > 1, "{distinct:?}");
    assert_eq!(
        sheet(&job)
            .await
            .matches("Path control G64 P0.005 mm, Q0")
            .count(),
        blended
    );

    let exact = json_request(
        "POST",
        &job.path("/post"),
        json!({"options":{"path_mode":"exact"}}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(exact["checks"][0]["status"], "pass", "{exact}");
    assert!(exact["files"][0]["cycleTimeJerkS"].is_number(), "{exact}");
    assert!(
        exact["sections"]
            .as_array()
            .unwrap()
            .iter()
            .all(|section| section["pathControl"] == json!({"mode":"G61"}))
    );
}

const DRILLED_PLATE: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/drilled-plate.step");

/// The plastic finishing rule and a pause-free program, on a plate with one
/// drilled hole: what the server shows of them.
#[tokio::test]
async fn an_acetal_plate_posts_one_full_depth_springless_finish_above_minimum_chip() {
    let name = "drilled-plate.step";
    let job = Job::upload_step(name, DRILLED_PLATE).await;
    job.plan(1).await;
    let plan = job.settings(json!({"material":"acetal"}), 1).await;
    assert_no_rubbing(name, &plan);
    assert_eq!(plan["settings"]["prefs"]["plasticFinish"], true);
    let profile = ops(&plan)
        .find(|op| op["name"] == "Mill outside profile")
        .unwrap();
    assert_eq!(profile["status"], "generated", "{profile}");
    assert_eq!(profile["params"]["springPasses"]["value"], 0);
    let depth = -profile["params"]["floorZ"]["value"].as_f64().unwrap();
    assert!(depth > 0.0, "{profile}");
    let finish = &profile["readouts"]["contourPasses"]["finishing"];
    let stepdown = finish["stepdownMm"].as_f64().unwrap();
    assert!((stepdown - depth).abs() < 1e-6, "{finish}");
    let finish_feed = finish["feedMmMin"].as_f64().unwrap();
    let radial_stock = profile["params"]["stepover"]["value"].as_f64().unwrap();
    assert_eq!(radial_stock, 0.3);
    assert!(!profile["calculationNotes"].to_string().contains("may rub"));

    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert!(
        posted["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|check| check["status"] == "pass")
    );
    let section = posted["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["op"] == profile["id"])
        .unwrap();
    let speeds = section["spindleSpeedsRpm"].as_array().unwrap();
    assert_eq!(speeds.len(), 1, "{section}");
    let rpm = speeds[0].as_f64().unwrap();
    let tool = plan["toolLibrary"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == profile["toolId"])
        .unwrap();
    let diameter = tool["diameter"].as_f64().unwrap();
    let flutes = tool["flutes"].as_f64().unwrap();
    let file = posted["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["name"] == section["file"])
        .unwrap();
    let bytes = response_bytes(
        request(
            "GET",
            file["url"].as_str().unwrap(),
            "",
            Body::empty(),
            None,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let program = std::str::from_utf8(&bytes).unwrap();
    assert_program_never_dwells_or_feeds_nowhere(name, program);
    // The scan above saw a drilling cycle.
    assert!(
        program.lines().any(|line| line.contains(" G81 ")),
        "{program}"
    );

    let start = section["startLine"].as_u64().unwrap() as usize;
    let end = section["endLine"].as_u64().unwrap() as usize;
    let mut finish_moves = 0;
    let factor = (1.0 - (1.0 - 2.0 * radial_stock / diameter).powi(2)).sqrt();
    for line in program.lines().skip(start - 1).take(end - start + 1) {
        let word = |prefix| {
            line.split_whitespace()
                .find_map(|word| word.strip_prefix(prefix)?.parse::<f64>().ok())
        };
        // The links between passes run at the same feed above the stock; the
        // finishing pass is the moves at that feed that end in it.
        let in_stock = word('Z').is_some_and(|z| z < 0.0);
        if let Some(feed) = word('F').filter(|feed| in_stock && (feed - finish_feed).abs() < 1e-5) {
            assert!((word('Z').unwrap() + depth).abs() < 1e-6, "{line}");
            let max_chip = feed / (rpm * flutes) * factor;
            // Acetal carbide wall-finishing profile minimum is 0.0044 × diameter.
            assert!(max_chip >= 0.0044 * diameter, "{max_chip:.8} mm");
            finish_moves += 1;
        }
    }
    // The plate has four straight sides and four corner arcs.
    assert_eq!(finish_moves, 8, "expected one finish loop");

    let id = profile["id"].as_str().unwrap();
    let edited = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"feed":finish_feed / 100.0, "springPasses":1}}),
            rev(&plan),
        )
        .await;
    assert_eq!(edited["op"]["status"], "generated", "{}", edited["op"]);
    let rubbing = edited["job"]["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["kind"] == "rubbing")
        .unwrap_or_else(|| panic!("no rubbing group: {}", edited["job"]["readiness"]));
    let notes: Vec<_> = rubbing["targets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|target| target["op"] == id)
        .filter_map(|target| target["text"].as_str())
        .collect();
    assert!(
        notes
            .iter()
            .any(|note| note.starts_with("Actual maximum chip thickness ")),
        "{notes:?}"
    );
    assert!(
        notes
            .iter()
            .any(|note| note.contains("0.0000 mm nominal chip thickness")),
        "{notes:?}"
    );
}

#[test]
fn the_program_scan_refuses_dwells_dead_feeds_and_feed_moves_to_nowhere() {
    let fine = "G0 X0 Y0 Z5\nG1 X0 Y0 Z-1 F100\nG1 X5 Y0 Z-1 F100\nG64 P0.005 Q0\n\
                G81 X1 Y1 Z-3 R1 F50\nG80\nG1 X5 Y0 Z-1 F100\n";
    assert_program_never_dwells_or_feeds_nowhere("fine", fine);
    for bad in [
        "G4 P1",
        "G82 X1 Y1 Z-3 R1 F50",
        "G89 X1 Y1 Z-3 R1 F50",
        "G81 X1 Y1 Z-3 R1 P0.2 F50",
        "G83 X1 Y1 Z-3 R1 Q1 P0.2 F50",
        "G1 X6 Y0 Z-1 F0",
        "G1 X5 Y0 Z-1 F100",
    ] {
        let program = format!("{fine}{bad}\n");
        let scan = || assert_program_never_dwells_or_feeds_nowhere(bad, &program);
        assert!(std::panic::catch_unwind(scan).is_err(), "{bad}");
    }
}
