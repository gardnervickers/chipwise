//! Checks on a posted job that hold for any part: the setup sheet's heights
//! against the posted moves, and the planned times against playback. The
//! coupon tests in tests/api and the whole-part tests run the same checks.

use chipwise_gcode::{
    contract::{EventKind, MachineConfig},
    linuxcnc::interpret,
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
    (checked_facing, checked_cycle)
}

/// Each operation's planned playback and cycle time against the playback of
/// the posted program, and each setup's totals against their sum. `snapshot`
/// is the job planned and verified.
pub(crate) async fn check_playback_times(job: &Job, snapshot: &Value) {
    let revision = rev(snapshot);
    for setup in snapshot["setups"].as_array().unwrap() {
        let manifest = get(&job.path(&format!(
            "/sim?rev={revision}&setup={}&resolution=32",
            setup["id"].as_str().unwrap()
        )))
        .await;
        let operations = manifest["ops"].as_array().unwrap();
        assert!(operations.len() > 1);
        let mut tool_changes = 0.;
        for path in operations {
            let op = op_by_id(snapshot, path["id"].as_str().unwrap());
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
        // The posted replay also times the program as its controller blends it.
        let machine = manifest["machineTotal"].as_f64().unwrap();
        let machine_ops: f64 = operations
            .iter()
            .map(|path| path["machineTime"].as_f64().unwrap())
            .sum();
        assert!(
            machine_ops > 0. && machine_ops <= machine + 1e-6,
            "{machine_ops} {machine}"
        );
        // The setup's time sums planned operation times; playback sums posted
        // ones, so the rounding allowed per operation adds up here.
        assert!(
            (total + tool_changes - setup["time"].as_f64().unwrap()).abs() < 0.01 + 1e-4 * total,
            "{total} + {tool_changes} against {}",
            setup["time"]
        );
    }
}
