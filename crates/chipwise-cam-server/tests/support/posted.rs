//! Checks on a posted job that hold for any part: the setup sheet's heights
//! against the posted moves, the planned times against playback, and where an
//! operation's posted feed moves run. The coupon tests in tests/api and the
//! whole-part tests run the same checks.

use chipwise_gcode::{
    contract::{EventKind, InterpretedProgram, MachineConfig, Plane, Segment},
    linuxcnc::interpret,
};
use chipwise_geom::{
    Point2,
    plane2d::{Containment, OffsetOptions, Region2, Seg2},
};

use crate::common::{
    Job, StatusCode, Value, get, json, json_request, op_by_id, request, response_bytes, rev,
};

/// One setup of a posted job: its sheet entry, its program and what the
/// height check found to compare in it.
pub(crate) struct PostedSetup {
    pub(crate) sheet: Value,
    pub(crate) program: String,
    /// The facing operation's closing retract was compared.
    pub(crate) facing_retract: bool,
    /// A canned drilling cycle's return was compared.
    pub(crate) cycle_retract: bool,
}

/// Post the job and compare every setup's sheet heights with the moves of its
/// program. Returns the setups in sheet order, and the text sheet with its
/// whitespace collapsed.
pub(crate) async fn check_sheet_heights(label: &str, job: &Job) -> (Vec<PostedSetup>, String) {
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
    assert_eq!(files.len(), setups.len(), "{label}: {}", post["checks"]);
    let mut posted = Vec::new();
    for setup in setups {
        let file = files
            .iter()
            .find(|file| file["name"] == setup["file"])
            .unwrap();
        let response = request("GET", file["url"].as_str().unwrap(), "", "", None).await;
        let program = String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap();
        let label = format!("{label} {}", setup["wcs"].as_str().unwrap());
        let (facing_retract, cycle_retract) = sheet_heights(&program, setup, &text, &label);
        posted.push(PostedSetup {
            sheet: setup.clone(),
            program,
            facing_retract,
            cycle_retract,
        });
    }
    (posted, text)
}

/// Compare one setup's sheet heights with the moves of its program. Returns
/// whether a facing retract and a canned drilling cycle's return were among
/// them.
fn sheet_heights(nc: &str, setup: &Value, text: &str, label: &str) -> (bool, bool) {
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
                // A program that sets no path mode leaves it to the controller.
                let Some(mode) = program.events.iter().rev().find(|event| {
                    event.kind == EventKind::PathControl && event.line <= motion.line
                }) else {
                    continue;
                };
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
            // The final facing move withdraws from the work, at feed or rapid.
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
    (checked_facing, checked_cycle)
}

/// Each operation's planned playback and cycle time against the simulation's
/// playback, and each setup's totals against their sum. `snapshot` is the
/// job planned; the machine's own times come with its verification.
pub(crate) async fn check_playback_times(job: &Job, snapshot: &Value) {
    let revision = rev(snapshot);
    job.verify(revision).await;
    for setup in snapshot["setups"].as_array().unwrap() {
        let manifest = get(&job.path(&format!(
            "/sim?rev={revision}&setup={}&resolution=32",
            setup["id"].as_str().unwrap()
        )))
        .await;
        let operations = manifest["ops"].as_array().unwrap();
        assert!(operations.len() > 1);
        assert_eq!(manifest["timing"], "controller");
        assert_eq!(manifest["volume"]["clock"], "move");
        let segments = &manifest["segments"];
        let mut tool_changes = 0.;
        for (index, path) in operations.iter().enumerate() {
            let op = op_by_id(snapshot, path["id"].as_str().unwrap());
            let playback = path["t1"].as_f64().unwrap() - path["t0"].as_f64().unwrap();
            // Verification independently times the posted lowering, without
            // dwell gaps. Playback uses that clock even before verification.
            let mut ramps = 0.;
            let mut plunges = 0.;
            let seconds: f64 = segments["op"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .filter(|(_, op)| **op == index)
                .map(|(i, _)| {
                    let elapsed =
                        segments["t1"][i].as_f64().unwrap() - segments["t0"][i].as_f64().unwrap();
                    let kind = segments["move"][i].as_u64().unwrap() as usize;
                    match segments["moves"][kind].as_str().unwrap() {
                        "ramp" => ramps += elapsed,
                        "plunge" => plunges += elapsed,
                        _ => {}
                    }
                    elapsed
                })
                .sum();
            for (label, expected) in [("ramps", ramps), ("plunges", plunges)] {
                let shown = op["timeBreakdown"][label].as_f64().unwrap();
                assert!(
                    (shown - expected).abs() <= 0.005001,
                    "{label} {shown} vs {expected}"
                );
            }
            assert!(
                (seconds - path["machineTime"].as_f64().unwrap()).abs() < 1e-6,
                "{path}"
            );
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
        // The posted replay also times the program as its controller blends it.
        let machine = manifest["machineTotal"].as_f64().unwrap();
        assert!((machine - total).abs() < 1e-6, "{machine} vs {total}");
        let machine_ops: f64 = operations
            .iter()
            .map(|path| path["machineTime"].as_f64().unwrap())
            .sum();
        assert!(
            machine_ops > 0. && machine_ops <= machine + 1e-6,
            "{machine_ops} {machine}"
        );
        // The setup sums rounded operation times, whereas the playback
        // total uses the unrounded controller durations.
        assert!(
            (total + tool_changes - setup["time"].as_f64().unwrap()).abs() < 0.01 + 1e-4 * total,
            "{total} + {tool_changes} against {}",
            setup["time"]
        );
    }
}

/// The feed moves of one operation's section of a posted program.
pub(crate) fn posted_feed_moves<'a>(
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

/// One-way finishing strokes share a direction. A descending approach
/// above the floor can run back along that same row before the stroke.
pub(crate) fn assert_posted_flat_rows<'a>(
    feeds: impl Iterator<Item = &'a Segment>,
    depth: f64,
    tolerance: f64,
    one_way: bool,
) {
    let mut rows_at_depth = 0;
    let mut direction: Option<[f64; 2]> = None;
    let mut ramps = Vec::new();
    for segment in feeds {
        let [x0, y0, z0] = segment.start_work;
        let [x1, y1, z1] = segment.end_work;
        let lateral = (x1 - x0).abs() > tolerance || (y1 - y0).abs() > tolerance;
        if z0.min(z1) <= depth + 1.0 && (lateral || segment.arc.is_some()) {
            if one_way {
                let length = (x1 - x0).hypot(y1 - y0);
                let stroke = [(x1 - x0) / length, (y1 - y0) / length];
                assert!(
                    segment.arc.is_none() && segment.spline.is_none(),
                    "{segment:?}"
                );
                if z0 > depth + tolerance && z0 - z1 > tolerance {
                    assert!(z1 >= depth - tolerance, "{segment:?}");
                    ramps.push((stroke, segment));
                } else {
                    let row = *direction.get_or_insert(stroke);
                    assert!(
                        row[0] * stroke[0] + row[1] * stroke[1] > 1.0 - 1e-6,
                        "{segment:?}"
                    );
                }
            }
            rows_at_depth +=
                usize::from((z0 - depth).abs() < tolerance && (z1 - depth).abs() < tolerance);
        }
    }
    assert!(rows_at_depth > 0, "No posted rows at Z{depth}");
    for (stroke, segment) in ramps {
        let row = direction.unwrap();
        assert!(
            (row[0] * stroke[0] + row[1] * stroke[1]).abs() > 1.0 - 1e-6,
            "Cross-row approach: {segment:?}"
        );
    }
}

/// The part's faces at `height` in the setup's frame, as a region shrunk by
/// `tolerance`. The setup must not rotate the part.
pub(crate) fn land_at(step: &[u8], setup: &Value, height: f64, tolerance: f64) -> Region2 {
    let part = chipwise_cam::analyse_step(step).unwrap();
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
            .all(|p| (p[2] - origin[2] - height).abs() < tolerance)
            .then(|| points.map(|p| Point2::new(p[0] - origin[0], p[1] - origin[1])))
    });
    Region2::from_projected_triangles(triangles, tolerance)
        .unwrap()
        .offset(-tolerance, OffsetOptions::default())
        .unwrap()
        .region
}

/// Check that no feed move crosses `land` while it is within `tolerance` of
/// `height`, and return the distance fed below that height.
pub(crate) fn distance_fed_below_a_land<'a>(
    feeds: impl Iterator<Item = &'a Segment>,
    land: &Region2,
    height: f64,
    tolerance: f64,
) -> f64 {
    let mut below = 0.0;
    for segment in feeds {
        let [x0, y0, z0] = segment.start_work;
        let [x1, y1, z1] = segment.end_work;
        if z0.max(z1) < height - tolerance {
            below += (x1 - x0).hypot(y1 - y0);
        }
        if z0.min(z1) > height + tolerance || z0.max(z1) < height - tolerance {
            continue;
        }
        assert!(segment.spline.is_none(), "{segment:?}");
        let start = Point2::new(x0, y0);
        let end = Point2::new(x1, y1);
        let (lo, hi) = if z0 == z1 {
            (0.0, 1.0)
        } else {
            let a = (height - tolerance - z0) / (z1 - z0);
            let b = (height + tolerance - z0) / (z1 - z0);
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
    below
}
