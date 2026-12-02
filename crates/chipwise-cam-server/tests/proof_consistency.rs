//! Record disagreements between the real router's snapshot, sheet and NC output.
//! Regenerate the workbench inputs with CHIPWISE_WRITE_PROOF_FIXTURES=1 and
//! cargo test -p chipwise-cam-server --test proof_consistency -- --include-ignored.

#[allow(dead_code)] // This binary uses a subset of the helpers shared by tests/api.rs.
#[path = "api/common.rs"]
mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    ops::Bound::{Excluded, Included},
    path::Path,
    time::Instant,
};

use chipwise_gcode::{
    contract::{MachineConfig, Severity},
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
    ViseCount,
    FeatureCount,
    ReadyWithUnfinishedWork,
    BottomZ(u64, u64), // sheet setup and operation numbers
    ApproachZ(u64, u64),
    SetupApproachZ(u64),
    ClearanceZ(u64, u64),
    HighestRapidZ(u64, u64),
    ToolList,
    SetupToolList(u64),
}

#[derive(Debug, PartialEq)]
enum Evidence<'a> {
    SheetStatus(&'a str),
    State(&'a str),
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
        stopped_above_vise: usize,
        features_without_cut: usize,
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

// A known gap is keyed by (Case, Check). Live values, including coverage
// counts, appear in diagnostics. Geometry checks distinguish individual rows
// so a disagreement on one operation cannot hide another.
use Check::*;

const KNOWN_GAPS: &[(Case, Check, &str)] = &[];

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
    assert_eq!(rev(&verification), current);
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
    compare_programs(case, &snapshot, &sheet, &post, &mut gaps).await;
    eprintln!("{case:?} completed in {:.2?}", started.elapsed());
    assert_known_gaps(case, &gaps);

    check_fixture(
        case.name(),
        &snapshot,
        &verification,
        Some(&post),
        label,
        unfinished,
    );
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

fn snapshot_is_checking(job: &Value) -> bool {
    job["readiness"]["state"] == "checking"
        || job["planning"] == true
        || (job["verification"]["current"] == false
            && job["verification"]["error"].is_null()
            && !job["planRevision"].is_null()
            && job["programEmpty"] != true)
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

/// A blocked sheet's status sentence that ends with `suffix`, such as
/// "6 operations switched off".
fn blocked_status_summary<'a>(sheet: &'a Value, suffix: &str) -> Option<&'a str> {
    rows(&sheet["status"]["sentences"]).find_map(|sentence| {
        let text = sentence.as_str()?.strip_suffix('.')?;
        text.ends_with(suffix).then_some(text)
    })
}

fn compare_readiness<'a>(
    case: Case,
    snapshot: &'a Value,
    verification: &Value,
    post: &'a Value,
    sheet: &'a Value,
    unfinished: Option<&str>,
    gaps: &mut Vec<Disagreement<'a>>,
) {
    assert!(
        !snapshot_is_checking(snapshot),
        "the terminal proof requires a settled snapshot"
    );
    let label = sheet["status"]["label"].as_str().unwrap();
    let sheet_state = match label {
        SHEET_READY => "ready",
        SHEET_INCOMPLETE => "incomplete",
        SHEET_BLOCKED => "blocked",
        _ => panic!("unexpected setup-sheet status {label:?}"),
    };
    let readiness = &snapshot["readiness"];
    let state = readiness["state"]
        .as_str()
        .expect("snapshot readiness state");
    let export_state = post["export"]["state"].as_str().expect("post export state");
    for (check, other) in [(SnapshotReadiness, state), (ExportReadiness, export_state)] {
        assert!(
            matches!(other, "ready" | "incomplete" | "blocked"),
            "{other}"
        );
        if sheet_state != other {
            gaps.push(Disagreement {
                case,
                check,
                sheet: Evidence::SheetStatus(label),
                other: Evidence::State(other),
            });
        }
    }

    let coverage = readiness["coverage"].as_object().expect("coverage counts");
    assert_eq!(coverage.len(), 4);
    let count = |field| coverage[field].as_u64().unwrap() as usize;
    let (off, left, vise, features) = (
        count("switchedOff"),
        count("materialLeft"),
        count("viseStopped"),
        count("featuresWithoutCut"),
    );
    let server_unfinished = rows(&readiness["unfinished"])
        .map(|phrase| phrase.as_str().expect("unfinished phrase"))
        .collect::<Vec<_>>();
    if let Some(unfinished) = unfinished {
        assert_eq!(server_unfinished.join(", "), unfinished, "{case:?}");
    } else {
        let sentences = sheet["status"]["sentences"].as_array().unwrap();
        assert!(sentences.ends_with(readiness["blockedCoverage"].as_array().unwrap()));
    }
    assert_eq!(off, ops(snapshot).filter(|op| is_switched_off(op)).count());
    assert_eq!(verification["leftoverCount"], left);
    let mut counts = vec![
        (
            SwitchedOffCount,
            sheet_count(
                unfinished.or_else(|| blocked_status_summary(sheet, "switched off")),
                "operation switched off",
                "operations switched off",
            )
            .or_else(|| (sheet_state == "blocked" && off == 0).then_some(0)),
            off,
        ),
        (
            MaterialLeftCount,
            sheet_count(
                unfinished.or_else(|| blocked_status_summary(sheet, "with material left")),
                "place with material left",
                "places with material left",
            ),
            left,
        ),
    ];
    if unfinished.is_some() {
        counts.extend([
            (
                ViseCount,
                sheet_count(
                    unfinished,
                    "operation stopped above the vise",
                    "operations stopped above the vise",
                ),
                vise,
            ),
            (
                FeatureCount,
                sheet_count(
                    unfinished,
                    "feature without its own cut",
                    "features without their own cut",
                ),
                features,
            ),
        ]);
    }
    for (check, sheet, other) in counts {
        if sheet != Some(other) {
            gaps.push(Disagreement {
                case,
                check,
                sheet: Evidence::Count(sheet),
                other: Evidence::Count(Some(other)),
            });
        }
    }

    let blockers = rows(&readiness["blockers"])
        .filter(|issue| issue["accepted"] != true)
        .count();
    let verified_blockers = rows(&verification["problems"])
        .filter(|issue| {
            issue["accepted"] != true
                && (issue["severity"] == "error" || issue["blocksPost"] == true)
        })
        .count();
    let blockers = blockers.max(verified_blockers);
    let (sheet_ready, export_ready, snapshot_ready) = (
        sheet_state == "ready",
        export_state == "ready",
        state == "ready",
    );
    if (sheet_ready || export_ready || snapshot_ready)
        && (snapshot["programEmpty"] == true
            || !server_unfinished.is_empty()
            || [off, blockers, left, vise, features]
                .into_iter()
                .any(|count| count > 0))
    {
        gaps.push(Disagreement {
            case,
            check: ReadyWithUnfinishedWork,
            sheet: Evidence::ReadyClaims {
                sheet: sheet_ready,
                export: export_ready,
                snapshot: snapshot_ready,
            },
            other: Evidence::Unfinished {
                switched_off: off,
                blockers,
                material_left: left,
                stopped_above_vise: vise,
                features_without_cut: features,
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
    snapshot: &Value,
    sheet: &Value,
    post: &Value,
    gaps: &mut Vec<Disagreement<'_>>,
) {
    let mut tools = BTreeSet::new();
    let mut file_count = 0;
    for setup in rows(&sheet["setups"]) {
        let setup_n = setup["n"].as_u64().unwrap();
        let sheet_tools = rows(&setup["tools"])
            .map(|number| u32::try_from(number.as_u64().unwrap()).unwrap())
            .collect();
        let Some(file) = rows(&post["files"]).find(|file| file["name"] == setup["file"]) else {
            assert_ne!(
                post["export"]["eligible"], true,
                "{case:?} eligible setup {} has no NC file",
                setup["n"]
            );
            let skipped = post["skippedSetups"].as_object().unwrap();
            let setup_id = snapshot["setups"][setup_n as usize - 1]["id"]
                .as_str()
                .unwrap();
            let reason = skipped[setup_id].as_str().unwrap();
            assert!(
                rows(&setup["hold"]).any(|fact| {
                    fact["label"] == "Program"
                        && fact["value"]
                            .as_str()
                            .and_then(|value| value.strip_prefix("Not posted: "))
                            .is_some_and(|shown| {
                                !reason.is_empty()
                                    && shown.trim_end_matches('.') == reason.trim_end_matches('.')
                            })
                }),
                "{case:?}: missing reason for unposted setup {setup_n}"
            );
            compare_tools(
                case,
                Check::SetupToolList(setup_n),
                sheet_tools,
                BTreeSet::new(),
                gaps,
            );
            assert!(setup["approach_z_mm"].is_null());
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
        let program_tools: BTreeSet<_> = lines
            .iter()
            .flat_map(|line| code_words(line))
            .filter(|word| word.starts_with('T'))
            .map(tool_number)
            .collect();
        assert_eq!(file["toolNumbers"], json!(program_tools), "{case:?}");
        tools.extend(program_tools.iter().copied());
        compare_tools(
            case,
            Check::SetupToolList(setup_n),
            sheet_tools,
            program_tools,
            gaps,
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
        let machine_lines: BTreeSet<_> = lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| {
                code_words(line)
                    .any(|word| matches!(word, "G28" | "G30" | "G53"))
                    .then_some(i + 1)
            })
            .collect();
        let mut controller_lines = machine_lines.clone();
        controller_lines.extend(lines.iter().enumerate().filter_map(|(i, line)| {
            code_words(line)
                .any(|word| matches!(word, "M6" | "M06"))
                .then_some(i + 1)
        }));
        let mut last_work_line = 0;
        let work_motions: Vec<_> = program
            .segments
            .iter()
            .filter(|segment| !segment.is_dwell() && !machine_lines.contains(&segment.line))
            .map(|segment| {
                // Independent readback has no machine-specific M6 position.
                let entering_work = last_work_line == 0
                    || controller_lines
                        .range((Excluded(last_work_line), Included(segment.line)))
                        .next()
                        .is_some();
                last_work_line = segment.line;
                let range = if segment.is_rapid() && entering_work {
                    let z = segment.end_work[2];
                    (z, z)
                } else {
                    segment.work_z_range()
                };
                (segment, range)
            })
            .collect();
        let headers: Vec<_> = lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| op_header(line).map(|number| (index + 1, number)))
            .collect();
        let mut matched = BTreeSet::new();
        let mut first_approach = None;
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
            let op_n = row["n"].as_u64().unwrap();
            let motions = work_motions
                .iter()
                .filter(|(segment, _)| (header + 1..next).contains(&segment.line));
            let bottom = motions
                .clone()
                .map(|(segment, (min_z, _))| {
                    assert_eq!(segment.work_offset, setup["wcs"], "{case:?}: OP {post_op}");
                    *min_z
                })
                .reduce(f64::min)
                .expect("work motion in posted OP block");
            let sheet_z = row["z"]["text"].as_str().unwrap();
            let sheet_bottom = (sheet_z != "—").then(|| sheet_z.replace('−', "-").parse().unwrap());
            compare_z(
                case,
                Check::BottomZ(setup_n, op_n),
                sheet_bottom,
                Some(bottom),
                gaps,
            );

            // Native XYZ entry explicitly sets Z before the XY positioning block.
            // Read the words even when an interpreter omits zero-length moves.
            let approach = entry_z(&lines[header..start - 1]);
            if let Some(z) = approach {
                first_approach = first_approach
                    .into_iter()
                    .chain([(start, z)])
                    .min_by_key(|&(line, _)| line);
            }
            let clearance = motions
                .clone()
                .filter(|(segment, _)| (start..=end).contains(&segment.line))
                .filter(|(segment, _)| {
                    segment.is_rapid()
                        && segment.start_work[2] == segment.end_work[2]
                        && segment.start_work[..2] != segment.end_work[..2]
                })
                .map(|(segment, _)| segment.end_work[2])
                .reduce(f64::max);
            // The sheet contract is the highest Z reached by a rapid in the
            // entire OP block, including entry and expanded canned-cycle rapids.
            let highest_rapid = motions
                .filter(|(segment, _)| segment.is_rapid())
                .map(|(_, (_, max_z))| *max_z)
                .chain(approach)
                .reduce(f64::max);
            let section = rows(&post["sections"])
                .find(|section| section["file"] == file["name"] && section["startLine"] == start)
                .expect("post section for the setup sheet's operation");
            assert_eq!(
                section["heights"]["highest_rapid_z_mm"], row["highest_rapid_z_mm"],
                "{case:?}: OP {post_op}"
            );
            for (field, check, program_z) in [
                (
                    "safe_z_after_tool_change_mm",
                    Check::ApproachZ(setup_n, op_n),
                    approach,
                ),
                (
                    "clearance_z_mm",
                    Check::ClearanceZ(setup_n, op_n),
                    clearance,
                ),
                (
                    "highest_rapid_z_mm",
                    Check::HighestRapidZ(setup_n, op_n),
                    highest_rapid,
                ),
            ] {
                compare_z(case, check, row[field].as_f64(), program_z, gaps);
            }
        }
        compare_z(
            case,
            Check::SetupApproachZ(setup_n),
            setup["approach_z_mm"].as_f64(),
            first_approach.map(|(_, z)| z),
            gaps,
        );
        assert_eq!(file["approachZMm"], setup["approach_z_mm"], "{case:?}");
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
    let sheet_tools = rows(&sheet["tools"])
        .map(|row| tool_number(row["tool"].as_str().unwrap()))
        .collect();
    compare_tools(case, Check::ToolList, sheet_tools, tools, gaps);
}

fn compare_tools(
    case: Case,
    check: Check,
    sheet: BTreeSet<u32>,
    program: BTreeSet<u32>,
    gaps: &mut Vec<Disagreement<'_>>,
) {
    if sheet != program {
        gaps.push(Disagreement {
            case,
            check,
            sheet: Evidence::Tools(sheet),
            other: Evidence::Tools(program),
        });
    }
}

fn entry_z(lines: &[&str]) -> Option<f64> {
    let change = lines
        .iter()
        .rposition(|line| code_words(line).any(|word| word == "M6"))?;
    let mut rapids = lines[change + 1..]
        .iter()
        .map(|line| code_words(line))
        .filter_map(|mut words| (words.next() == Some("G0")).then_some(words));
    let z = rapids.next()?.next()?.strip_prefix('Z')?.parse().ok()?;
    rapids
        .next()?
        .any(|word| word.starts_with(['X', 'Y']))
        .then_some(z)
}

fn compare_z(
    case: Case,
    check: Check,
    sheet: Option<f64>,
    program: Option<f64>,
    gaps: &mut Vec<Disagreement<'_>>,
) {
    if match (sheet, program) {
        (Some(sheet), Some(program)) => (sheet - program).abs() > Z_TOLERANCE_MM,
        _ => sheet != program,
    } {
        gaps.push(Disagreement {
            case,
            check,
            sheet: Evidence::Z(sheet),
            other: Evidence::Z(program),
        });
    }
}

fn fixture_blockers(readiness: &Value, verification: &Value) -> (Vec<Value>, Vec<Vec<Value>>) {
    // readyClaim counts blockers that share a left group as one row. Retain
    // that relationship only where it affects the count.
    let left_groups: BTreeMap<_, _> = rows(&verification["problemGroups"])
        .filter(|group| group["kind"] == "left")
        .flat_map(|group| {
            rows(&group["locations"])
                .filter_map(|location| Some((location["problem"].as_u64()?, group["id"].as_u64()?)))
        })
        .collect();
    let mut blockers = Vec::new();
    let mut shared = BTreeMap::<_, Vec<_>>::new();
    for issue in rows(&readiness["blockers"]) {
        let accepted = issue["accepted"] == true;
        let blocker = json!({"kind": issue["kind"], "accepted": accepted});
        let group = issue["target"]["problem"]
            .as_u64()
            .and_then(|problem| left_groups.get(&problem));
        if let Some(group) = group.filter(|_| !accepted && issue["kind"] != "switchedOff") {
            shared.entry(*group).or_default().push(blocker);
        } else {
            blockers.push(blocker);
        }
    }
    let mut groups = Vec::new();
    for mut members in shared.into_values() {
        if members.len() > 1 {
            members.sort_by_cached_key(Value::to_string);
            groups.push(members);
        } else {
            blockers.extend(members);
        }
    }
    blockers.sort_by_cached_key(Value::to_string);
    groups.sort_by_cached_key(|members| serde_json::to_string(members).unwrap());
    (blockers, groups)
}

fn check_fixture(
    name: &str,
    job: &Value,
    verification: &Value,
    post: Option<&Value>,
    label: &str,
    unfinished: Option<&str>,
) {
    let readiness = &job["readiness"];
    let (blockers, blocker_groups) = fixture_blockers(readiness, verification);
    let stock_review_changed = rows(&verification["problems"])
        .any(|issue| issue["stockReviewChanged"] == true && issue["accepted"] != true);
    let job_current = job["verification"]["current"] != false;
    let plan_failed = job["planRevision"].is_null();
    let verified = job["programEmpty"] != true
        && verification["current"] == true
        && job_current
        && !plan_failed
        && !snapshot_is_checking(job);
    let fixture = json!({
        "job": {
            "readiness": {
                "state": readiness["state"],
                "coverage": readiness["coverage"],
                "unfinished": readiness["unfinished"],
                "blockers": blockers,
                "blockerGroups": blocker_groups,
            },
            "planFailed": plan_failed,
            "verification": {
                "current": job_current,
                "error": job["verification"]["error"].as_str().is_some_and(|error| !error.is_empty()),
            },
        },
        "verification": {
            "current": verification["current"] != false,
            "verified": verified,
            "stockReviewChanged": stock_review_changed,
        },
        "post": post.map(|post| json!({
            "state": post["export"]["state"],
            "blockedReasonCount": rows(&post["export"]["blockedReasons"]).count(),
        })),
        "sheet": {"statusLabel": label, "unfinished": unfinished.unwrap_or_default()},
    });
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../cam/web-next/tests/fixtures/proof-consistency");
    let path = dir.join(format!("{name}.json"));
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

#[tokio::test]
async fn empty_program_has_one_blocker_and_no_ready_claim() {
    const MESSAGE: &str = chipwise_cam::NO_TOOLPATHS;
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let mut saved = get(&job.path("/file")).await;
    for op in saved["engine"]["operations"].as_array_mut().unwrap() {
        op["enabled"] = false.into();
    }
    let edit = job.edit("PUT", "/file", saved, rev(&initial)).await;
    let revision = rev(&edit);
    job.plan(revision).await;
    let verification = job.verify(revision).await;
    let snapshot = get(&job.path("")).await;
    assert_eq!(rev(&snapshot), revision);
    assert_eq!(snapshot["verification"]["current"], true);
    assert!(!snapshot_is_checking(&snapshot));
    assert_eq!(snapshot["programEmpty"], true);
    assert_eq!(snapshot["readiness"]["state"], "blocked");
    assert_eq!(snapshot["readiness"]["unfinished"], json!([]));
    assert_eq!(
        snapshot["readiness"]["coverage"],
        json!({"switchedOff":0, "materialLeft":0, "viseStopped":0, "featuresWithoutCut":0})
    );
    assert_eq!(
        snapshot["readiness"]["blockers"],
        json!([{"kind":"noToolpaths", "text":MESSAGE, "target":{},
            "safetyCritical":false, "postDisposition":"resolve"}])
    );
    let refused = json_request(
        "POST",
        &job.path("/post"),
        json!({}),
        Some(rev(&snapshot)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(refused["error"], MESSAGE);
    let sheet = get(&job.path("/setup-sheet.json")).await;
    assert_eq!(sheet["status"]["label"], SHEET_BLOCKED);
    assert_eq!(sheet["status"]["sentences"][0], format!("{MESSAGE}."));
    let text = request(
        "GET",
        &job.path("/setup-sheet.txt"),
        "",
        axum::body::Body::empty(),
        None,
    )
    .await;
    let text = response_bytes(text, StatusCode::OK).await;
    assert_eq!(String::from_utf8(text).unwrap().matches(MESSAGE).count(), 1);
    check_fixture(
        "empty-program",
        &snapshot,
        &verification,
        None,
        SHEET_BLOCKED,
        None,
    );
}
