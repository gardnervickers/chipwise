//! Record disagreements between the real router's snapshot, sheet and NC output.
//! Regenerate the workbench inputs with CHIPWISE_WRITE_PROOF_FIXTURES=1 and
//! cargo test -p chipwise-cam-server --test proof_consistency -- --include-ignored.

#[allow(dead_code)] // This binary uses a subset of the helpers shared by tests/api.rs.
#[path = "api/common.rs"]
mod common;

use std::{collections::BTreeSet, fs, path::Path, time::Instant};

use chipwise_gcode::{
    contract::{MachineConfig, Plane, Segment, Severity},
    linuxcnc::{interpret, source_lines},
};

use common::{
    Job, StatusCode, Value, facing, get, json, json_request, op_by_id, ops, request,
    response_bytes, rev,
};

const Z_TOLERANCE_MM: f64 = 0.01;
const SHEET_READY: &str = "READY TO RUN";
const SHEET_INCOMPLETE: &str = "POSTED — PART INCOMPLETE";
const SHEET_BLOCKED: &str = "NOT READY — DO NOT RUN";
const UNFINISHED_PREFIX: &str = "The program leaves part of the job undone: ";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Case {
    Bracket,
    Manifold,
    Mold,
    ManifoldFinishesOff,
    MoldAir,
    MoldTabs,
    UserDisabledFinish,
    BracketBlocker,
}

impl Case {
    fn name(self) -> &'static str {
        match self {
            Self::Bracket => "bracket",
            Self::Manifold => "manifold",
            Self::Mold => "mold",
            Self::ManifoldFinishesOff => "manifold-finishes-off",
            Self::MoldAir => "mold-air",
            Self::MoldTabs => "mold-tabs",
            Self::UserDisabledFinish => "user-disabled-finish",
            Self::BracketBlocker => "bracket-blocker",
        }
    }

    fn sample(self) -> &'static str {
        match self {
            Self::Bracket | Self::BracketBlocker => "bracket",
            Self::Manifold | Self::ManifoldFinishesOff => "manifold",
            _ => "mold",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Check {
    ExportReadiness,
    SnapshotReadiness,
    SwitchedOffCount,
    MaterialLeftCount,
    ReadyWithUnfinishedWork,
    BottomZ(u64, u64), // sheet setup and operation numbers
    ClearanceVsApproach(u64, u64),
    RetractVsApproach(u64, u64),
    ToolList,
}

#[derive(Debug, PartialEq)]
enum Evidence<'a> {
    SheetStatus(&'a str),
    ExportEligible(bool),
    SnapshotState(&'a str),
    Count(Option<usize>),
    ReadyClaims {
        sheet: bool,
        export: bool,
        snapshot: bool,
    },
    Unfinished {
        switched_off: usize,
        blockers: usize,
        material_left: usize,
    },
    Z(Option<f64>),
    Tools(BTreeSet<u32>),
}

#[derive(Debug)]
struct Disagreement<'a> {
    case: Case,
    check: Check,
    sheet: Evidence<'a>,
    other: Evidence<'a>,
}

// Keys include the operation when a geometry comparison disagrees, so an
// existing gap cannot hide a regression in another operation of the same job.
const EXPORT_WITH_GAPS: &str = "Post eligibility allows incomplete machining coverage.";
const SNAPSHOT_WITH_GAPS: &str = "Snapshot ready means verification found no posting blocker.";
const READY_WITH_GAPS: &str =
    "Export and snapshot allow planner-switched-off work and stock notes.";
const LEFT_COUNT_OMITTED: &str = "The blocked sheet omits its material-left total.";
const CLEARANCE_SCOPE: &str = "The sheet's highest local clearance excludes entry positioning.";
const RETRACT_SCOPE: &str =
    "The highest local retract and first positioning traverse use different heights.";
const UNPOSTED_SETUP_TOOLS: &str = "The sheet includes a tool from the unposted second setup.";

use Case::*;
use Check::*;

const KNOWN_GAPS: &[(Case, Check, &str)] = &[
    (Bracket, ExportReadiness, EXPORT_WITH_GAPS),
    (Bracket, SnapshotReadiness, SNAPSHOT_WITH_GAPS),
    (Bracket, ReadyWithUnfinishedWork, READY_WITH_GAPS),
    (Bracket, RetractVsApproach(1, 1), RETRACT_SCOPE),
    (Bracket, ClearanceVsApproach(1, 2), CLEARANCE_SCOPE),
    (Bracket, RetractVsApproach(1, 3), RETRACT_SCOPE),
    (Bracket, ClearanceVsApproach(1, 9), CLEARANCE_SCOPE),
    (Bracket, RetractVsApproach(1, 9), RETRACT_SCOPE),
    (Bracket, RetractVsApproach(1, 10), RETRACT_SCOPE),
    (Bracket, ClearanceVsApproach(1, 11), CLEARANCE_SCOPE),
    (Bracket, RetractVsApproach(1, 11), RETRACT_SCOPE),
    (Bracket, RetractVsApproach(1, 12), RETRACT_SCOPE),
    (Bracket, ClearanceVsApproach(1, 13), CLEARANCE_SCOPE),
    (Bracket, RetractVsApproach(1, 13), RETRACT_SCOPE),
    (Bracket, ClearanceVsApproach(1, 14), CLEARANCE_SCOPE),
    (Bracket, RetractVsApproach(1, 14), RETRACT_SCOPE),
    (Bracket, ClearanceVsApproach(1, 15), CLEARANCE_SCOPE),
    (Bracket, RetractVsApproach(1, 15), RETRACT_SCOPE),
    (Bracket, RetractVsApproach(1, 20), RETRACT_SCOPE),
    (Bracket, RetractVsApproach(1, 21), RETRACT_SCOPE),
    (Bracket, RetractVsApproach(2, 22), RETRACT_SCOPE),
    (Bracket, RetractVsApproach(2, 23), RETRACT_SCOPE),
    (Manifold, ExportReadiness, EXPORT_WITH_GAPS),
    (Manifold, SnapshotReadiness, SNAPSHOT_WITH_GAPS),
    (Manifold, ReadyWithUnfinishedWork, READY_WITH_GAPS),
    (Manifold, RetractVsApproach(1, 1), RETRACT_SCOPE),
    (Manifold, ClearanceVsApproach(1, 2), CLEARANCE_SCOPE),
    (Manifold, RetractVsApproach(1, 3), RETRACT_SCOPE),
    (Manifold, RetractVsApproach(1, 11), RETRACT_SCOPE),
    (Manifold, ClearanceVsApproach(1, 12), CLEARANCE_SCOPE),
    (Manifold, RetractVsApproach(1, 12), RETRACT_SCOPE),
    (Manifold, RetractVsApproach(1, 13), RETRACT_SCOPE),
    (Manifold, ClearanceVsApproach(1, 14), CLEARANCE_SCOPE),
    (Manifold, RetractVsApproach(1, 14), RETRACT_SCOPE),
    (Manifold, RetractVsApproach(1, 16), RETRACT_SCOPE),
    (Manifold, RetractVsApproach(2, 17), RETRACT_SCOPE),
    (Manifold, ClearanceVsApproach(2, 18), CLEARANCE_SCOPE),
    (Manifold, RetractVsApproach(2, 19), RETRACT_SCOPE),
    (Manifold, RetractVsApproach(2, 20), RETRACT_SCOPE),
    (Manifold, ClearanceVsApproach(2, 22), CLEARANCE_SCOPE),
    (Manifold, RetractVsApproach(2, 22), RETRACT_SCOPE),
    (Mold, ExportReadiness, EXPORT_WITH_GAPS),
    (Mold, SnapshotReadiness, SNAPSHOT_WITH_GAPS),
    (Mold, ReadyWithUnfinishedWork, READY_WITH_GAPS),
    (Mold, RetractVsApproach(1, 1), RETRACT_SCOPE),
    (Mold, ClearanceVsApproach(1, 2), CLEARANCE_SCOPE),
    (Mold, RetractVsApproach(1, 5), RETRACT_SCOPE),
    (Mold, RetractVsApproach(1, 11), RETRACT_SCOPE),
    (ManifoldFinishesOff, ExportReadiness, EXPORT_WITH_GAPS),
    (ManifoldFinishesOff, SnapshotReadiness, SNAPSHOT_WITH_GAPS),
    (
        ManifoldFinishesOff,
        ReadyWithUnfinishedWork,
        READY_WITH_GAPS,
    ),
    (ManifoldFinishesOff, RetractVsApproach(1, 1), RETRACT_SCOPE),
    (ManifoldFinishesOff, RetractVsApproach(1, 2), RETRACT_SCOPE),
    (ManifoldFinishesOff, RetractVsApproach(1, 3), RETRACT_SCOPE),
    (ManifoldFinishesOff, RetractVsApproach(1, 11), RETRACT_SCOPE),
    (
        ManifoldFinishesOff,
        ClearanceVsApproach(1, 12),
        CLEARANCE_SCOPE,
    ),
    (ManifoldFinishesOff, RetractVsApproach(1, 12), RETRACT_SCOPE),
    (ManifoldFinishesOff, RetractVsApproach(1, 13), RETRACT_SCOPE),
    (
        ManifoldFinishesOff,
        ClearanceVsApproach(1, 14),
        CLEARANCE_SCOPE,
    ),
    (ManifoldFinishesOff, RetractVsApproach(1, 14), RETRACT_SCOPE),
    (ManifoldFinishesOff, RetractVsApproach(1, 16), RETRACT_SCOPE),
    (ManifoldFinishesOff, RetractVsApproach(2, 17), RETRACT_SCOPE),
    (ManifoldFinishesOff, RetractVsApproach(2, 18), RETRACT_SCOPE),
    (ManifoldFinishesOff, RetractVsApproach(2, 19), RETRACT_SCOPE),
    (ManifoldFinishesOff, RetractVsApproach(2, 20), RETRACT_SCOPE),
    (
        ManifoldFinishesOff,
        ClearanceVsApproach(2, 22),
        CLEARANCE_SCOPE,
    ),
    (ManifoldFinishesOff, RetractVsApproach(2, 22), RETRACT_SCOPE),
    (MoldAir, MaterialLeftCount, LEFT_COUNT_OMITTED),
    (MoldTabs, ExportReadiness, EXPORT_WITH_GAPS),
    (MoldTabs, SnapshotReadiness, SNAPSHOT_WITH_GAPS),
    (MoldTabs, ReadyWithUnfinishedWork, READY_WITH_GAPS),
    (MoldTabs, RetractVsApproach(1, 1), RETRACT_SCOPE),
    (MoldTabs, RetractVsApproach(1, 2), RETRACT_SCOPE),
    (MoldTabs, RetractVsApproach(1, 5), RETRACT_SCOPE),
    (MoldTabs, RetractVsApproach(1, 11), RETRACT_SCOPE),
    (UserDisabledFinish, ExportReadiness, EXPORT_WITH_GAPS),
    (UserDisabledFinish, SnapshotReadiness, SNAPSHOT_WITH_GAPS),
    (UserDisabledFinish, ReadyWithUnfinishedWork, READY_WITH_GAPS),
    (UserDisabledFinish, RetractVsApproach(1, 1), RETRACT_SCOPE),
    (
        UserDisabledFinish,
        ClearanceVsApproach(1, 2),
        CLEARANCE_SCOPE,
    ),
    (UserDisabledFinish, RetractVsApproach(1, 5), RETRACT_SCOPE),
    (UserDisabledFinish, RetractVsApproach(1, 11), RETRACT_SCOPE),
    (BracketBlocker, MaterialLeftCount, LEFT_COUNT_OMITTED),
    (BracketBlocker, ClearanceVsApproach(1, 2), CLEARANCE_SCOPE),
    (BracketBlocker, ClearanceVsApproach(1, 9), CLEARANCE_SCOPE),
    (BracketBlocker, RetractVsApproach(1, 9), RETRACT_SCOPE),
    (BracketBlocker, RetractVsApproach(1, 10), RETRACT_SCOPE),
    (BracketBlocker, ClearanceVsApproach(1, 11), CLEARANCE_SCOPE),
    (BracketBlocker, RetractVsApproach(1, 11), RETRACT_SCOPE),
    (BracketBlocker, RetractVsApproach(1, 12), RETRACT_SCOPE),
    (BracketBlocker, ClearanceVsApproach(1, 13), CLEARANCE_SCOPE),
    (BracketBlocker, RetractVsApproach(1, 13), RETRACT_SCOPE),
    (BracketBlocker, ClearanceVsApproach(1, 14), CLEARANCE_SCOPE),
    (BracketBlocker, RetractVsApproach(1, 14), RETRACT_SCOPE),
    (BracketBlocker, ClearanceVsApproach(1, 15), CLEARANCE_SCOPE),
    (BracketBlocker, RetractVsApproach(1, 15), RETRACT_SCOPE),
    (BracketBlocker, RetractVsApproach(1, 20), RETRACT_SCOPE),
    (BracketBlocker, ToolList, UNPOSTED_SETUP_TOOLS),
];

fn assert_known_gaps(case: Case, observed: &[Disagreement<'_>]) {
    let expected = KNOWN_GAPS
        .iter()
        .filter_map(|&(gap_case, check, reason)| (gap_case == case).then_some((check, reason)))
        .collect::<Vec<_>>();
    let actual: BTreeSet<_> = observed.iter().map(|gap| gap.check).collect();
    let keys: BTreeSet<_> = expected.iter().map(|&(check, _)| check).collect();
    assert_eq!(
        actual.len(),
        observed.len(),
        "duplicate observations for {case:?}"
    );
    assert_eq!(
        keys.len(),
        expected.len(),
        "duplicate KNOWN_GAPS keys for {case:?}"
    );
    for gap in observed {
        let reason = expected
            .iter()
            .find_map(|&(check, reason)| (check == gap.check).then_some(reason));
        eprintln!(
            "{:?} {:?} | {:?} | {:?} | {}",
            gap.case,
            gap.check,
            gap.sheet,
            gap.other,
            reason.unwrap_or("NEW GAP"),
        );
    }
    let new: Vec<_> = actual.difference(&keys).collect();
    let gone: Vec<_> = keys.difference(&actual).collect();
    assert!(
        new.is_empty() && gone.is_empty(),
        "{case:?}: new disagreements: {new:?}; resolved disagreements: {gone:?}. Delete each resolved row from KNOWN_GAPS."
    );
}

async fn check_case(case: Case) {
    let job = Job::sample(case.sample()).await;
    let started = Instant::now();
    let initial = job.plan(1).await;
    let current = match case {
        Case::ManifoldFinishesOff => {
            // Trial N8 used Delrin. Let the planner switch off finishes for
            // incoming stock rather than setting the user-enabled flag.
            let plan = job
                .settings(json!({"material":"acetal"}), rev(&initial))
                .await;
            assert!(
                ops(&plan)
                    .filter(|op| matches!(op["kind"].as_str(), Some("flatFinish" | "wallFinish")))
                    .any(is_switched_off)
            );
            rev(&plan)
        }
        Case::MoldAir => {
            let plan = job
                .settings(json!({"coolant":"air","post":"linuxcnc"}), rev(&initial))
                .await;
            assert_eq!(plan["settings"]["coolantStatus"]["value"], "air");
            assert!(
                rows(&plan["readiness"]["blockers"])
                    .any(|issue| issue["kind"] == "unsupported_coolant")
            );
            rev(&plan)
        }
        Case::MoldTabs => {
            let plan = job
                .settings(
                    json!({"material":"acetal","coolant":"off","workholding":"plate",
                       "post":"linuxcnc","prefs":{"plasticFinish":true}}),
                    rev(&initial),
                )
                .await;
            let profile = ops(&plan)
                .find(|op| op["name"] == "Mill outside profile")
                .unwrap();
            let id = profile["id"].as_str().unwrap();
            let edit = job
                .edit(
                    "PATCH",
                    &format!("/ops/{id}"),
                    json!({"params":{"holdingTabs":true}}),
                    rev(&plan),
                )
                .await;
            let updated = job.plan(rev(&edit)).await;
            let profile = op_by_id(&updated, id);
            assert_eq!(profile["status"], "generated");
            assert_eq!(profile["params"]["holdingTabs"]["value"], true);
            rev(&edit)
        }
        Case::UserDisabledFinish => {
            let finish = ops(&initial)
                .find(|op| op["name"] == "Cross finish surface")
                .unwrap();
            assert_eq!(finish["status"], "generated");
            let id = finish["id"].as_str().unwrap();
            let edit = job
                .edit(
                    "PATCH",
                    &format!("/ops/{id}"),
                    json!({"enabled":false}),
                    rev(&initial),
                )
                .await;
            let updated = job.plan(rev(&edit)).await;
            let disabled = op_by_id(&updated, id);
            assert_eq!(disabled["enabled"], false);
            assert!(disabled["switchedOff"].is_null());
            rev(&edit)
        }
        Case::BracketBlocker => {
            // The same near-zero facing depth as tests/api/refusals.rs.
            let id = facing(&initial)["id"].as_str().unwrap();
            let edit = job
                .edit(
                    "PATCH",
                    &format!("/ops/{id}"),
                    json!({"params":{"floorZ":-0.00001}}),
                    rev(&initial),
                )
                .await;
            assert_eq!(
                edit["op"]["refusal"]["code"], "empty_region",
                "{}",
                edit["op"]
            );
            rev(&edit)
        }
        _ => rev(&initial),
    };
    let verification = job.verify(current).await;
    let snapshot = job.plan(current).await;
    assert_eq!(rev(&snapshot), current);
    assert_eq!(snapshot["verification"]["current"], true);
    if case == Case::BracketBlocker {
        assert!(
            rows(&snapshot["readiness"]["blockers"]).any(|blocker| blocker["accepted"] != true)
        );
    }
    let post = json_request(
        "POST",
        &job.path("/post"),
        json!({}),
        Some(current),
        StatusCode::OK,
    )
    .await;
    assert_eq!(rev(&post), current);
    let key = post["postKey"].as_str().unwrap();
    let sheet = get(&job.path(&format!("/setup-sheet.json?post={key}"))).await;
    let label = sheet["status"]["label"].as_str().unwrap();
    let unfinished = sheet_unfinished(&sheet, label);
    let mut gaps = Vec::new();
    compare_readiness(
        case,
        &snapshot,
        &verification,
        &post,
        &sheet,
        unfinished,
        &mut gaps,
    );
    compare_programs(case, &sheet, &post, &mut gaps).await;
    check_fixture(case, &snapshot, &verification, &post, label, unfinished);
    eprintln!("{case:?} completed in {:.2?}", started.elapsed());
    assert_known_gaps(case, &gaps);
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().expect("array in router response").iter()
}

fn is_switched_off(op: &Value) -> bool {
    op["enabled"] == false
        && op["switchedOff"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty())
}

fn sheet_unfinished<'a>(sheet: &'a Value, label: &str) -> Option<&'a str> {
    match label {
        SHEET_READY => Some(""),
        SHEET_INCOMPLETE => Some(
            rows(&sheet["status"]["sentences"])
                .find_map(|sentence| {
                    let text = sentence.as_str()?.strip_prefix(UNFINISHED_PREFIX)?;
                    Some(text.split_once('.')?.0)
                })
                .expect("unfinished text in partial setup sheet"),
        ),
        // A blocked sheet prints blockers instead of the coverage summary.
        SHEET_BLOCKED => None,
        _ => panic!("unexpected setup-sheet status {label:?}"),
    }
}

fn coverage_count(text: &str, singular: &str, plural: &str) -> Option<usize> {
    let (count, phrase) = text.split_once(' ')?;
    (phrase == singular || phrase == plural).then(|| count.parse().expect("numeric sheet count"))
}

fn sheet_count(unfinished: Option<&str>, singular: &str, plural: &str) -> Option<usize> {
    unfinished.map(|text| {
        text.split(", ")
            .find_map(|item| coverage_count(item, singular, plural))
            .unwrap_or(0)
    })
}

fn sheet_switched_off(sheet: &Value, unfinished: Option<&str>) -> Option<usize> {
    let singular = "operation switched off";
    let plural = "operations switched off";
    sheet_count(unfinished, singular, plural).or_else(|| {
        // A blocked sheet can still print the grouped note. The check table
        // can be capped, so a missing row does not establish a count of zero.
        rows(&sheet["checks"]).find_map(|check| {
            let (heading, _) = check["text"].as_str()?.split_once(':')?;
            coverage_count(heading, singular, plural)
        })
    })
}

fn compare_readiness<'a>(
    case: Case,
    snapshot: &'a Value,
    verification: &Value,
    post: &Value,
    sheet: &'a Value,
    unfinished: Option<&str>,
    gaps: &mut Vec<Disagreement<'a>>,
) {
    let label = sheet["status"]["label"].as_str().unwrap();
    let state = snapshot["readiness"]["state"].as_str().unwrap();
    let eligible = post["export"]["eligible"].as_bool().unwrap();
    let sheet_ready = label == SHEET_READY;
    let snapshot_ready = state == "ready";
    assert!(matches!(state, "ready" | "blocked"), "{state}");
    if sheet_ready != eligible {
        gaps.push(Disagreement {
            case,
            check: Check::ExportReadiness,
            sheet: Evidence::SheetStatus(label),
            other: Evidence::ExportEligible(eligible),
        });
    }
    if sheet_ready != snapshot_ready {
        gaps.push(Disagreement {
            case,
            check: Check::SnapshotReadiness,
            sheet: Evidence::SheetStatus(label),
            other: Evidence::SnapshotState(state),
        });
    }

    let off = ops(snapshot).filter(|op| is_switched_off(op)).count();
    let left = snapshot["readiness"]["leftoverCount"].as_u64().unwrap() as usize;
    assert_eq!(verification["leftoverCount"], left);
    for (check, sheet, other) in [
        (
            Check::SwitchedOffCount,
            sheet_switched_off(sheet, unfinished),
            off,
        ),
        (
            Check::MaterialLeftCount,
            sheet_count(
                unfinished,
                "place with material left",
                "places with material left",
            ),
            left,
        ),
    ] {
        if sheet != Some(other) {
            gaps.push(Disagreement {
                case,
                check,
                sheet: Evidence::Count(sheet),
                other: Evidence::Count(Some(other)),
            });
        }
    }

    let blockers = rows(&snapshot["readiness"]["blockers"])
        .filter(|issue| issue["accepted"] != true)
        .count();
    let verified_blockers = rows(&verification["problems"])
        .filter(|issue| {
            issue["accepted"] != true
                && (issue["severity"] == "error" || issue["blocksPost"] == true)
        })
        .count();
    let blockers = blockers.max(verified_blockers);
    if (sheet_ready || eligible || snapshot_ready) && (off > 0 || blockers > 0 || left > 0) {
        gaps.push(Disagreement {
            case,
            check: Check::ReadyWithUnfinishedWork,
            sheet: Evidence::ReadyClaims {
                sheet: sheet_ready,
                export: eligible,
                snapshot: snapshot_ready,
            },
            other: Evidence::Unfinished {
                switched_off: off,
                blockers,
                material_left: left,
            },
        });
    }
}

fn tool_number(tool: &str) -> u32 {
    tool.strip_prefix('T').unwrap().parse().unwrap()
}

// The native LinuxCNC emitter space-delimits words and places any trailing
// comment after the words. Ignore comments, controller home and machine moves.
fn code_words(line: &str) -> impl Iterator<Item = &str> + Clone {
    line.split(['(', ';']).next().unwrap().split_whitespace()
}

fn op_header(line: &str) -> Option<u64> {
    let (number, _) = line
        .trim()
        .strip_prefix("(OP ")?
        .strip_suffix(')')?
        .split_once(':')?;
    Some(number.parse().expect("number in posted OP comment"))
}

async fn compare_programs(
    case: Case,
    sheet: &Value,
    post: &Value,
    gaps: &mut Vec<Disagreement<'_>>,
) {
    let mut tools = BTreeSet::new();
    let mut file_count = 0;
    for setup in rows(&sheet["setups"]) {
        let Some(file) = rows(&post["files"]).find(|file| file["name"] == setup["file"]) else {
            assert_ne!(
                post["export"]["eligible"], true,
                "{case:?} eligible setup {} has no NC file",
                setup["n"]
            );
            eprintln!("{case:?} setup {} has no NC file", setup["n"]);
            continue;
        };
        file_count += 1;
        let bytes = response_bytes(
            request("GET", file["url"].as_str().unwrap(), "", "", None).await,
            StatusCode::OK,
        )
        .await;
        let nc = std::str::from_utf8(&bytes).unwrap();
        let lines: Vec<_> = source_lines(nc).collect();
        tools.extend(
            lines
                .iter()
                .flat_map(|line| code_words(line))
                .filter(|word| word.starts_with('T'))
                .map(tool_number),
        );
        let program = interpret(nc, &MachineConfig::default());
        assert!(program.program_ended, "{case:?}: {:?}", program.diagnostics);
        assert!(
            program
                .diagnostics
                .iter()
                .all(|finding| finding.severity != Severity::Error),
            "{case:?}: {:?}",
            program.diagnostics
        );
        let headers: Vec<_> = lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| op_header(line).map(|number| (index + 1, number)))
            .collect();
        let mut matched = BTreeSet::new();
        for row in rows(&setup["ops"]) {
            let sheet_lines = row["lines"].as_str().unwrap();
            let Some((start, end)) = sheet_lines.split_once('–') else {
                continue; // A refused/skipped sheet row has no posted motion.
            };
            let (start, end): (usize, usize) = (start.parse().unwrap(), end.parse().unwrap());
            let block = headers
                .partition_point(|&(line, _)| line < start)
                .checked_sub(1)
                .expect("sheet path starts inside a posted OP block");
            let (header, post_op) = headers[block];
            let next = headers
                .get(block + 1)
                .map_or(lines.len() + 1, |&(line, _)| line);
            assert!(
                start <= end && end < next,
                "{case:?}: sheet lines {sheet_lines} spill out of OP {post_op}"
            );
            assert!(
                matched.insert(block),
                "{case:?}: OP {post_op} matched twice"
            );
            let setup_n = setup["n"].as_u64().unwrap();
            let op_n = row["n"].as_u64().unwrap();
            let motions = program.segments.iter().filter(|segment| {
                (header + 1..next).contains(&segment.line)
                    && !segment.is_dwell()
                    && !code_words(lines[segment.line - 1])
                        .any(|word| matches!(word, "G28" | "G30" | "G53"))
            });
            // For straight motion and XY-plane arcs the extrema of the
            // commanded Z are endpoints. Exclude the initial controller pose.
            let bottom = motions
                .clone()
                .map(|segment| {
                    assert_eq!(segment.work_offset, setup["wcs"], "{case:?}: OP {post_op}");
                    assert!(
                        segment
                            .arc
                            .as_ref()
                            .is_none_or(|arc| arc.plane == Plane::Xy),
                        "Z extrema of non-XY arcs need support"
                    );
                    assert!(
                        segment.spline.is_none(),
                        "Z extrema of splines need support"
                    );
                    segment.end_work[2]
                })
                .reduce(f64::min)
                .expect("work motion in posted OP block");
            let sheet_z = row["z"]["text"].as_str().unwrap();
            let sheet_bottom = (sheet_z != "—").then(|| sheet_z.replace('−', "-").parse().unwrap());
            compare_z(
                case,
                Check::BottomZ(setup_n, op_n),
                sheet_bottom,
                bottom,
                gaps,
            );

            // The first positioning traverse is the approach height from N10.
            // A separate vertical move can first establish Z after M6. For a
            // canned cycle, use the decoded approach before the first feed.
            let approach = motions
                .take_while(|segment| segment.is_rapid())
                .find(|segment| {
                    is_lateral(segment)
                        || code_words(lines[segment.line - 1])
                            .any(|word| word.starts_with(['X', 'Y']))
                })
                .map(|segment| segment.end_work[2]);
            for (field, check) in [
                ("clearance_z_mm", Check::ClearanceVsApproach(setup_n, op_n)),
                ("retract_z_mm", Check::RetractVsApproach(setup_n, op_n)),
            ] {
                if let Some(height) = row[field].as_f64() {
                    if let Some(approach) = approach {
                        compare_z(case, check, Some(height), approach, gaps);
                    } else {
                        eprintln!(
                            "{case:?} {check:?}: no positioning traverse before the first feed"
                        );
                    }
                }
            }
        }
        assert_eq!(
            matched.len(),
            headers.len(),
            "{case:?}: unmatched NC operation in {}",
            setup["file"]
        );
    }
    assert_eq!(
        file_count,
        rows(&post["files"]).count(),
        "{case:?}: unmatched NC file"
    );
    if file_count > 0 {
        let sheet_tools = rows(&sheet["tools"])
            .map(|row| tool_number(row["tool"].as_str().unwrap()))
            .collect();
        if sheet_tools != tools {
            gaps.push(Disagreement {
                case,
                check: Check::ToolList,
                sheet: Evidence::Tools(sheet_tools),
                other: Evidence::Tools(tools),
            });
        }
    }
}

fn is_lateral(segment: &Segment) -> bool {
    segment.start_work[..2] != segment.end_work[..2]
}

fn compare_z(
    case: Case,
    check: Check,
    sheet: Option<f64>,
    program: f64,
    gaps: &mut Vec<Disagreement<'_>>,
) {
    if sheet.is_none_or(|sheet| (sheet - program).abs() > Z_TOLERANCE_MM) {
        gaps.push(Disagreement {
            case,
            check,
            sheet: Evidence::Z(sheet),
            other: Evidence::Z(Some(program)),
        });
    }
}

fn fields(value: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|&key| value.get(key).map(|value| (key.to_owned(), value.clone())))
            .collect(),
    )
}

fn check_fixture(
    case: Case,
    job: &Value,
    verification: &Value,
    post: &Value,
    label: &str,
    unfinished: Option<&str>,
) {
    // Store the inputs read by readyClaim, excluding job UUIDs, file URLs,
    // confirmation keys and verification geometry.
    let setups: Vec<_> = rows(&job["setups"])
        .map(|setup| {
            let ops: Vec<_> = rows(&setup["ops"])
                .map(|op| fields(op, &["enabled", "switchedOff"]))
                .collect();
            json!({"ops":ops})
        })
        .collect();
    let notes: Vec<_> = rows(&job["readiness"]["notes"])
        .map(|note| {
            let mut projected = fields(note, &["status", "kind", "count"]);
            if let Some(target) = note.get("target") {
                projected["target"] = fields(target, &["feature"]);
            }
            if let Some(targets) = note["targets"].as_array() {
                let targets: Vec<_> = targets
                    .iter()
                    .map(|target| fields(target, &["feature"]))
                    .collect();
                projected["targets"] = json!(targets);
            }
            projected
        })
        .collect();
    let blockers: Vec<_> = rows(&job["readiness"]["blockers"])
        .map(|issue| {
            let mut projected = fields(issue, &["kind", "accepted", "text"]);
            projected["target"] = fields(&issue["target"], &["problem"]);
            projected
        })
        .collect();
    let problems: Vec<_> = rows(&verification["problems"])
        .map(|problem| fields(problem, &["accepted", "stockReviewChanged"]))
        .collect();
    let groups: Vec<_> = rows(&verification["problemGroups"])
        .filter(|group| group["kind"] == "left")
        .map(|group| {
            let mut projected = fields(
                group,
                &["id", "kind", "count", "regionCount", "maxThickness"],
            );
            if let Some(feature) = group.get("nearestFeature") {
                projected["nearestFeature"] = fields(feature, &["name"]);
            }
            let locations: Vec<_> = rows(&group["locations"])
                .map(|location| fields(location, &["problem", "regionDescription", "depth"]))
                .collect();
            projected["locations"] = json!(locations);
            projected
        })
        .collect();
    let verified = job["programEmpty"] != true
        && verification["current"] == true
        && job["verification"]["current"] != false
        && !job["planRevision"].is_null()
        && job["readiness"]["state"] != "working";
    let fixture = json!({
        "state": {
            "job":{"rev":job["rev"],"planRevision":job["planRevision"],"setups":setups,
                   "readiness":{"state":job["readiness"]["state"],"blockers":blockers,"notes":notes},
                   "verification":{"error":job["verification"]["error"],"current":job["verification"]["current"]}},
            "verification":{"rev":verification["rev"],"current":verification["current"],"problems":problems,"problemGroups":groups},
            "verified":verified,"blocked":job["readiness"]["state"] == "blocked",
            "postResult":{"rev":post["rev"],"export":{"eligible":post["export"]["eligible"],"blockedReasons":post["export"]["blockedReasons"]}},
        },
        "sheet":{"statusLabel":label,"unfinished":unfinished.unwrap_or_default()},
    });
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../cam/web-next/tests/fixtures/proof-consistency");
    let path = dir.join(format!("{}.json", case.name()));
    if std::env::var("CHIPWISE_WRITE_PROOF_FIXTURES").as_deref() == Ok("1") {
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            path,
            format!("{}\n", serde_json::to_string_pretty(&fixture).unwrap()),
        )
        .unwrap();
    } else {
        let expected: Value = serde_json::from_slice(&fs::read(&path).unwrap_or_else(|err| {
            panic!(
                "Read {}: {err}. Regenerate the proof fixtures.",
                path.display()
            )
        }))
        .unwrap();
        assert_eq!(
            fixture,
            expected,
            "{} changed. Regenerate and review the proof fixture.",
            path.display()
        );
    }
}

#[tokio::test]
async fn default_bracket() {
    check_case(Case::Bracket).await;
}

#[tokio::test]
async fn default_manifold() {
    check_case(Case::Manifold).await;
}

#[tokio::test]
async fn default_mold() {
    check_case(Case::Mold).await;
}

#[tokio::test]
#[ignore = "replans and verifies both manifold setups with Delrin; run with --include-ignored"]
async fn manifold_finishes_off() {
    check_case(Case::ManifoldFinishesOff).await;
}

#[tokio::test]
async fn mold_air() {
    check_case(Case::MoldAir).await;
}

#[tokio::test]
async fn mold_tabs() {
    check_case(Case::MoldTabs).await;
}

#[tokio::test]
async fn user_disabled_finish() {
    check_case(Case::UserDisabledFinish).await;
}

#[tokio::test]
async fn bracket_blocker() {
    check_case(Case::BracketBlocker).await;
}
