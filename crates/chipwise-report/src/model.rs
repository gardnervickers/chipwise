use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chipwise_gcode::linuxcnc::interpret_with_block_trace;
use chrono::Local;
use serde::Serialize;
use serde_json::Value;

use crate::diagram::{self, Bounds, DiagramInput, FeatureGeometry};
use crate::format::{
    MISSING, compact, dimensions, integer, length, opt, posted_length, sentence, shown, signed,
    time,
};
use crate::input::ProgramParam as P;
use crate::input::{
    self, Job, Note, Op, OperationHeights, Origin, Param, PostResult, Problem, ReportInput, Setup,
    Stock, Tool, WorkholdingAdequacy,
};
use crate::program_facts::{ProgramFacts, extract_program_facts};

mod holds;
mod readiness;

pub use holds::{Hold, HoldCause, HoldSetup, HoldTarget};
pub use readiness::Warning;

#[derive(Debug, Serialize)]
pub struct SheetModel {
    pub stem: String,
    pub file: String,
    pub part_size: String,
    pub programs: String,
    pub rev: String,
    pub sha: String,
    pub generated_at: String,
    pub status: Status,
    /// Each hold of the current export once, by its own cause, setup and
    /// target. The status says each in its own line.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<Hold>,
    pub facts: Vec<Fact>,
    pub tools: Vec<ToolRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_length_note: Option<&'static str>,
    pub checks: Vec<Tagged>,
    /// Each warning the sheet shows once, by its cause and target. The
    /// checks word each, beside its operation where that row shows it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Warning>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<chipwise_finding::FindingEvidence>,
    pub setups: Vec<SetupPage>,
    pub total_time: String,
    pub total_changes: usize,
    pub total_ops: usize,
    pub footer: String,
    pub pages: usize,
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub class: &'static str,
    pub label: String,
    pub sentences: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more: Option<usize>,
}

impl Status {
    fn draft(reason: &str) -> Self {
        Self {
            class: "draft",
            label: "DRAFT — NOT POSTED".into(),
            sentences: vec![reason.into()],
            more: None,
        }
    }

    /// The posted program passed its checks, whether or not it finishes the part.
    fn runs(&self) -> bool {
        matches!(self.class, "ok" | "partial")
    }
}

#[derive(Debug, Serialize)]
pub struct Fact {
    pub label: &'static str,
    pub value: String,
    pub detail: String,
}

impl Fact {
    fn new(label: &'static str, value: impl AsRef<str>, detail: impl Into<String>) -> Self {
        Self {
            label,
            value: shown(value.as_ref()).into(),
            detail: detail.into(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Tagged {
    pub class: &'static str,
    pub tag: &'static str,
    pub text: String,
}

impl Tagged {
    fn new(tag: &'static str, text: impl AsRef<str>) -> Self {
        let class = match tag {
            "Pass" => "ok",
            "Fail" | "Invalid" => "bad",
            "Note" => "note",
            "Override" => "ovr",
            _ => "info",
        };
        Self {
            class,
            tag,
            text: sentence(text.as_ref()),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ToolRow {
    pub tool: String,
    pub description: String,
    pub diameter: String,
    pub flute_length: String,
    pub stickout: String,
    pub holder: String,
    pub used_in: String,
    pub note: String,
}

#[derive(Debug, Serialize)]
pub struct SetupPage {
    pub n: usize,
    pub name: String,
    pub side: String,
    pub holding: String,
    pub wcs: String,
    pub origin: String,
    pub file: String,
    pub program: String,
    pub lines: String,
    pub bytes: String,
    pub time: String,
    pub changes: usize,
    /// Tool numbers programmed for this setup.
    pub tools: BTreeSet<u32>,
    /// Work Z of the setup's first positioning traverse after a tool change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approach_z_mm: Option<f64>,
    pub steps_title: String,
    pub steps: Vec<String>,
    pub hold: Vec<Fact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workholding_adequacy: Option<WorkholdingAdequacy>,
    pub top_svg: String,
    pub front_svg: String,
    pub caption: String,
    pub ops: Vec<OpRow>,
    pub disabled: Vec<String>,
    pub has_overrides: bool,
}

#[derive(Debug, Serialize)]
pub struct OpRow {
    pub n: u32,
    pub name: String,
    pub hint: String,
    pub tool: String,
    pub rpm: Cell,
    pub feed: Cell,
    pub ap: Cell,
    pub ae: Cell,
    pub z: Cell,
    pub lines: String,
    pub time: String,
    #[serde(flatten)]
    pub heights: OperationHeights,
    /// Physical rotary positions in degrees, keyed by joint letter.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub rotary_index: BTreeMap<String, f64>,
    pub notes: Vec<Tagged>,
}

#[derive(Debug, Serialize)]
pub struct Cell {
    pub text: String,
    pub overridden: bool,
    pub invalid: bool,
}

fn cell(param: Option<&Param>, fallback: Option<f64>, format: fn(f64) -> String) -> Cell {
    Cell {
        text: opt(
            param.and_then(|p| input::number(p.value())).or(fallback),
            format,
        ),
        overridden: param.is_some_and(Param::overridden),
        invalid: param.is_some_and(|p| !p.valid()),
    }
}

fn value_text(value: &Value, format: fn(f64) -> String) -> String {
    if let Some(number) = input::number(value) {
        format(number)
    } else if let Some(text) = value.as_str() {
        shown(text).into()
    } else if value.is_null() {
        MISSING.into()
    } else if let (Some(edge), Some(at)) =
        (value.get("edge"), value.get("at").and_then(Value::as_f64))
    {
        // A place picked along a part edge.
        let edge = edge
            .as_str()
            .map_or_else(|| edge.to_string(), |id| id.replace("edge-", ""));
        format!("edge {edge}, {:.0}% along", at * 100.0)
    } else {
        value.to_string()
    }
}

fn op_name(op: &Op) -> &str {
    first(&op.name, &op.kind)
}

fn first<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.trim().is_empty() {
        fallback
    } else {
        value
    }
}

fn join(parts: impl IntoIterator<Item = String>, separator: &str) -> String {
    parts
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

fn matching(id: &str, setup: &Setup, index: usize) -> bool {
    !id.is_empty() && (id == setup.id || id.parse::<usize>().ok() == Some(index + 1))
}

fn problem_text(problem: &Problem) -> String {
    if !problem.text.is_empty() {
        return problem.text.clone();
    }
    let mut text: String = match problem.kind.as_str() {
        "left" => "Material left".into(),
        "collision" => "Collision".into(),
        "gouge" => "Gouge".into(),
        "limit" => "Limit exceeded".into(),
        other => first(other, "Verification problem").into(),
    };
    if !problem.what.is_empty() {
        text.push_str(&format!(" involving {}", problem.what));
    }
    if !problem.with.is_empty() {
        let connector = if problem.what.is_empty() {
            "with"
        } else {
            "and"
        };
        text.push_str(&format!(" {connector} {}", problem.with));
    }
    if let Some(depth) = problem.depth {
        text.push_str(&format!(" ({:.2} mm)", depth));
    }
    append_problem_location(&mut text, problem);
    text
}

fn append_problem_location(text: &mut String, problem: &Problem) {
    let strip_punctuation =
        |text: &mut String| text.truncate(text.trim_end_matches(['.', '!', '?']).len());
    if let Some(line) = problem.line {
        let location = format!("line {line}");
        if !text.to_ascii_lowercase().contains(&location) {
            strip_punctuation(text);
            text.push_str(&format!(" at {location}"));
        }
    }
    if let Some([x, y, z]) = problem.xyz {
        let location = format!("X {} Y {} Z {}", length(x), length(y), length(z));
        if !text.contains(&location) {
            strip_punctuation(text);
            text.push_str(&format!(" at {location}"));
        }
    }
}

fn for_op(problem: &Problem, setup: &Setup, index: usize, op: &Op) -> bool {
    !op.id.is_empty()
        && problem.op == op.id
        && (problem.setup.is_empty() || matching(&problem.setup, setup, index))
}

fn problem_on_sheet(job: &Job, problem: &Problem, accepted: bool) -> String {
    let mut text = problem_text(problem);
    if !accepted && problem.severity == "error" && !problem.text.is_empty() {
        append_problem_location(&mut text, problem);
    }
    for (i, setup) in job.setups.iter().enumerate() {
        if let Some((j, op)) = setup
            .ops
            .iter()
            .enumerate()
            .find(|(_, op)| for_op(problem, setup, i, op))
        {
            text = format!(
                "{} (setup {}, op {})",
                text.trim_end_matches('.'),
                i + 1,
                op_number(op, j)
            );
            break;
        }
    }
    accepted_text(text, problem, accepted)
}

fn accepted_text(text: String, problem: &Problem, accepted: bool) -> String {
    let mut text = sentence(&text);
    if accepted && !problem.acceptance_note.is_empty() {
        text.push_str(&format!(
            " Accepted by the programmer: {}",
            sentence(&problem.acceptance_note)
        ));
    }
    text
}

fn op_number(op: &Op, index: usize) -> u32 {
    op.n.unwrap_or(index as u32 + 1)
}

fn job_failed(job: &Job) -> bool {
    job.verification.error.is_some()
        || (job.planning == Some(false)
            && job.plan_revision.is_none()
            && job.readiness.state == "blocked")
}

fn checking_reason(job: &Job) -> Option<&'static str> {
    if job.planning == Some(true) {
        return Some("Planning is still pending.");
    }
    (job.readiness.state == "checking"
        || (!job.program_empty && !job_failed(job) && job.verification.current == Some(false)))
    .then_some("Verification is still pending.")
}

fn revision_post(input: &ReportInput) -> Option<&PostResult> {
    input
        .post
        .as_ref()
        .filter(|post| post.rev.is_some() && post.rev == input.job.rev)
}

fn current_post(input: &ReportInput) -> Option<&PostResult> {
    revision_post(input).filter(|post| {
        !job_failed(&input.job)
            && checking_reason(&input.job).is_none()
            && post.export.state != "checking"
    })
}

fn verification_is_current(verify: &input::Verification, rev: Option<u64>) -> bool {
    verify.current == Some(true) && verify.rev.is_none_or(|verified| rev == Some(verified))
}

fn status(input: &ReportInput, holds: &[Hold], checks: &mut Vec<Tagged>) -> Status {
    let job = &input.job;
    if job.readiness.state != "blocked" {
        if let Some(reason) = checking_reason(job) {
            return Status::draft(reason);
        }
        if revision_post(input).is_some_and(|post| post.export.state == "checking") {
            return Status::draft("Verification is still pending.");
        }
    }
    let verify = input.verify.as_ref();
    let post = current_post(input);
    let post_state = post.map_or("", |p| p.export.state.as_str());
    let state = if job.readiness.state == "blocked" {
        "blocked"
    } else {
        first(post_state, &job.readiness.state)
    };
    // Old post results without an export state still get the existing checks
    // on their posting evidence.
    let legacy_post = post_state.is_empty();
    let legacy_input = legacy_post && (post.is_some() || job.readiness.coverage.is_none());
    let mut blockers = if state == "blocked" || legacy_input {
        // A replay of another revision says nothing of this one's holds.
        let current = verify.filter(|verify| verification_is_current(verify, job.rev));
        readiness::blockers(job, post, current, holds)
    } else {
        Vec::new()
    };
    if state == "blocked" && blockers.is_empty() {
        let text = if job.readiness.state == "blocked" {
            "The job reports that it is blocked."
        } else if post.is_some_and(|p| p.export.eligible == Some(false)) {
            "The post result is ineligible for export."
        } else {
            "The post reports that it is blocked."
        };
        blockers.push(text.into());
    }
    if blockers.is_empty() && legacy_post && post.is_some_and(|p| p.export.eligible == Some(false))
    {
        blockers.push("The post result is ineligible for export.".into());
    }
    let older_post = matches!(
        (input.post.as_ref().and_then(|post| post.rev), job.rev),
        (Some(post), Some(job)) if post < job
    );
    if blockers.is_empty() && (input.post.is_none() || older_post) {
        let text = if input.post.is_some() {
            "The post result is older than the job revision."
        } else {
            "No posted program is available."
        };
        return Status::draft(text);
    }
    let verify_current = verify.is_none_or(|verify| verification_is_current(verify, job.rev));
    if blockers.is_empty() {
        if !matches!(state, "ready" | "incomplete") {
            blockers.push("The job has no current ready state.".into());
        } else if legacy_post && job.readiness.coverage.is_none() {
            blockers.push("The job has no machining coverage for this revision.".into());
        }
        if post.is_none() {
            blockers.push("The post revision could not be matched to the job revision.".into());
        } else if legacy_post && post.is_some_and(|p| p.export.eligible != Some(true)) {
            blockers.push("The post result has no eligible export.".into());
        }
        if !verify_current {
            blockers.push("Verification is out of date or its revision is unknown.".into());
        }
    }
    if !blockers.is_empty() {
        const MAX_BLOCKERS: usize = 6;
        let more = if blockers.len() > MAX_BLOCKERS {
            let remaining = blockers.split_off(MAX_BLOCKERS);
            let count = remaining.len();
            for text in remaining {
                if !checks.iter().any(|check| check.text == text) {
                    checks.push(Tagged::new("Fail", text));
                }
            }
            Some(count)
        } else {
            None
        };
        blockers.extend(unfinished(job).into_iter().map(|line| format!("{line}.")));
        return Status {
            class: "bad",
            label: "NOT READY — DO NOT RUN".into(),
            sentences: blockers,
            more,
        };
    }
    let summary = verify.map_or("", |v| &v.summary);
    let summary = first(summary, post.map_or("", |p| &p.summary));
    let summary = first(
        summary,
        post.and_then(|p| p.checks.iter().find(|c| c.status == "pass"))
            .map_or("", |c| &c.text),
    );
    let unfinished = unfinished(job);
    // Coverage explains the posted state. Missing counts never authorize a
    // sheet to upgrade an explicitly incomplete program to ready.
    let incomplete = state == "incomplete";
    let notes = checks.iter().filter(|check| check.tag == "Note").count();
    let accepted = checks
        .iter()
        .filter(|check| check.tag == "Accepted")
        .count();
    let summary = sentence(first(
        summary,
        "Current posted program is eligible for export",
    ));
    let summary = if incomplete && unfinished.is_empty() {
        format!("The program leaves part of the job undone. {summary}")
    } else if incomplete {
        format!(
            "The program leaves part of the job undone: {}. {summary}",
            unfinished.join(", ")
        )
    } else {
        summary
    };
    // Warnings never hold the program, but a sheet with warnings standing
    // never reads a plain ready.
    let warnings = job.readiness.warnings;
    Status {
        class: if incomplete || warnings > 0 {
            "partial"
        } else {
            "ok"
        },
        label: if incomplete {
            "POSTED — PART INCOMPLETE".into()
        } else if warnings > 0 {
            format!(
                "READY WITH {warnings} {}",
                if warnings == 1 { "WARNING" } else { "WARNINGS" }
            )
        } else {
            "READY TO RUN".into()
        },
        more: None,
        sentences: vec![
            summary,
            format!(
                "{notes} {} and {accepted} accepted {} {}.",
                if notes == 1 { "note" } else { "notes" },
                if accepted == 1 { "item" } else { "items" },
                if checks.len() > readiness::MAX_CHECKS {
                    "for this job"
                } else {
                    "below"
                }
            ),
        ],
    }
}

/// What the program leaves undone, from the typed counts: a toolpath not in
/// the program or switched off. Stock left is never named.
fn unfinished(job: &Job) -> Vec<String> {
    let Some(coverage) = &job.readiness.coverage else {
        return Vec::new();
    };
    [
        (
            coverage.left_out,
            "toolpath not in the program",
            "toolpaths not in the program",
        ),
        (
            coverage.switched_off,
            "operation switched off",
            "operations switched off",
        ),
    ]
    .into_iter()
    .filter(|(count, _, _)| *count > 0)
    .map(|(count, one, many)| format!("{count} {}", if count == 1 { one } else { many }))
    .collect()
}

fn check_tag(status: &str, default: &'static str) -> &'static str {
    match status {
        "pass" => "Pass",
        "note" => "Note",
        "fail" => "Fail",
        "info" => "Info",
        _ => default,
    }
}

fn tool_for<'a>(input: &'a ReportInput, op: &Op) -> Option<&'a Tool> {
    input.tools.find(&op.tool_id, |t| &t.id).or_else(|| {
        let number = op.tool_number.or_else(|| input::tool_number(&op.tool_id))?;
        tool_by_number(input, number)
    })
}

fn tool_by_number(input: &ReportInput, number: u32) -> Option<&Tool> {
    input
        .tools
        .values()
        .find(|t| t.number.or_else(|| input::tool_number(&t.id)) == Some(number))
}

fn tool_key(input: &ReportInput, op: &Op) -> Option<ToolKey> {
    let tool = tool_for(input, op);
    let number = op
        .tool_number
        .or_else(|| tool.and_then(|t| t.number.or_else(|| input::tool_number(&t.id))))
        .or_else(|| input::tool_number(&op.tool_id));
    number
        .map(ToolKey::Number)
        .or_else(|| (!op.tool_id.is_empty()).then(|| ToolKey::Id(op.tool_id.clone())))
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ToolKey {
    Number(u32),
    Id(String),
}

#[derive(Default)]
struct ToolUse<'a> {
    item: Option<&'a Tool>,
    description: &'a str,
    stickout: Option<f64>,
    reduction: Option<f64>,
    length_registers: BTreeSet<u32>,
    used_in: BTreeMap<usize, Vec<u32>>,
}

fn max(a: &mut Option<f64>, b: Option<f64>) {
    if let Some(b) = b {
        *a = Some(a.map_or(b, |a| a.max(b)));
    }
}

fn stickout(op: &Op, tool: Option<&Tool>) -> Option<f64> {
    op.params
        .number(P::Stickout)
        .or_else(|| tool.and_then(|t| t.stickout))
}

fn long_reach_ratio(tool: Option<&Tool>, stickout: Option<f64>) -> Option<f64> {
    let tool = tool?;
    let dia = tool.dia.filter(|d| *d > 0.0)?;
    let ratio = stickout? / dia;
    if ratio <= 4.0 {
        return None;
    }
    // These are cutter catalog kinds.
    let kind = tool.kind.to_ascii_lowercase().replace(['-', '_', ' '], "");
    matches!(
        kind.as_str(),
        "flat"
            | "ball"
            | "bull"
            | "ballnose"
            | "bullnose"
            | "endmill"
            | "flatendmill"
            | "ballendmill"
            | "bullendmill"
            | "ballnoseendmill"
            | "bullnoseendmill"
            | "singlefluteendmill"
            | "facemill"
            | "chamfer"
            | "chamfermill"
            | "deburr"
            | "deburrmill"
            | "chamferdeburr"
            | "chamfer/deburr"
            | "engraving"
            | "engravingmill"
    )
    .then_some(ratio)
}

fn op_section<'a>(
    input: &'a ReportInput,
    setup: &Setup,
    index: usize,
    op: &Op,
) -> Option<&'a input::Section> {
    current_post(input)?.sections.iter().find(|section| {
        !op.id.is_empty()
            && section.op == op.id
            && (section.setup.is_empty() || matching(&section.setup, setup, index))
    })
}

fn op_tool_numbers(
    section: Option<&input::Section>,
    primary: Option<&ToolKey>,
    setup_tools: &BTreeSet<u32>,
) -> Vec<u32> {
    let Some(section) = section else {
        return Vec::new();
    };
    let fallback = match primary {
        Some(ToolKey::Number(number)) => std::slice::from_ref(number),
        _ => &[],
    };
    section
        .tool_numbers
        .as_deref()
        .unwrap_or(fallback)
        .iter()
        .copied()
        .filter(|number| setup_tools.contains(number))
        .collect()
}

fn tool_rows(input: &ReportInput, pages: &[SetupPage]) -> Vec<ToolRow> {
    let mut tools = BTreeMap::<u32, ToolUse>::new();
    let post = current_post(input);
    let posted_tools = post.and_then(|post| post.setup_tools.as_ref());
    let cutter_wear = post.and_then(|post| post.cutter_wear.as_ref());
    for &number in pages.iter().flat_map(|page| &page.tools) {
        tools.entry(number).or_default().item = tool_by_number(input, number);
    }
    // Legacy posts can supply only a cutter-wear register for a preloaded tool.
    if let Some(wear) = cutter_wear.filter(|_| tools.is_empty() && !post_files(input).is_empty()) {
        for &number in &wear.registers {
            tools.entry(number).or_default().item = tool_by_number(input, number);
        }
    }
    if let Some(setups) = posted_tools {
        for tool in setups.iter().flat_map(|setup| &setup.assignments) {
            if let Some(row) = tools.get_mut(&tool.number) {
                row.length_registers.insert(tool.length_register);
            }
        }
    }
    for (i, (setup, page)) in input.job.setups.iter().zip(pages).enumerate() {
        for (j, op) in setup
            .ops
            .iter()
            .enumerate()
            .filter(|(_, op)| op.enabled && op.status != "skipped")
        {
            let primary = tool_key(input, op);
            let numbers = op_tool_numbers(
                op_section(input, setup, i, op),
                primary.as_ref(),
                &page.tools,
            );
            for number in numbers {
                let describes_tool = primary == Some(ToolKey::Number(number));
                let entry = tools.entry(number).or_default();
                if describes_tool {
                    entry.item = entry.item.or_else(|| tool_for(input, op));
                    entry.description = first(entry.description, &op.tool_description);
                    let stickout = stickout(op, entry.item);
                    max(&mut entry.stickout, stickout);
                    if long_reach_ratio(entry.item, stickout).is_some() {
                        max(&mut entry.reduction, op.readouts.feed_reduction_pct);
                    }
                }
                entry
                    .used_in
                    .entry(i + 1)
                    .or_default()
                    .push(op_number(op, j));
            }
        }
    }
    tools
        .into_iter()
        .map(|(number, usage)| {
            let wear_note = match cutter_wear {
                Some(wear) if wear.registers.contains(&number) => {
                    format!(
                        "For D{number} wear, set the tool-table diameter to twice the signed radial correction (mm), within ±{} mm. Enter 0 for the nominal path.",
                        compact(wear.max_diameter_mm),
                    )
                }
                _ => String::new(),
            };
            let dia = usage.item.and_then(|t| t.dia);
            let stickout = usage
                .stickout
                .or_else(|| usage.item.and_then(|t| t.stickout));
            ToolRow {
                tool: format!("T{number}"),
                description: shown(first(
                    usage.description,
                    usage.item.map_or("", |t| &t.description),
                ))
                .into(),
                diameter: opt(dia, length),
                flute_length: opt(usage.item.and_then(|t| t.flute_len), length),
                stickout: opt(stickout, length),
                holder: shown(usage.item.map_or("", |t| &t.holder)).into(),
                used_in: usage
                    .used_in
                    .into_iter()
                    .map(|(i, ops)| {
                        format!(
                            "{i}: {}",
                            ops.iter().map(u32::to_string).collect::<Vec<_>>().join(" ")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" · "),
                note: join(
                    [
                        usage
                            .length_registers
                            .iter()
                            .map(|h| format!("H{h}"))
                            .collect::<Vec<_>>()
                            .join(" "),
                        long_reach_ratio(usage.item, stickout).map_or_else(String::new, |r| {
                            let mut note = format!("Long reach, L/D {}.", length(r));
                            if let Some(reduction) = usage.reduction {
                                note.push_str(&format!(" Feeds reduced {} %.", compact(reduction)));
                            }
                            note
                        }),
                        wear_note,
                    ],
                    " · ",
                ),
            }
        })
        .collect()
}

fn op_status(value: &str) -> &str {
    match value {
        "noTool" => "No tool selected",
        "refused" => "Operation refused",
        "uncertain" => "Operation uncertain",
        "blocked" => "Operation blocked",
        "skipped" => "Skipped",
        _ => value,
    }
}

fn field(key: &str) -> (&str, fn(f64) -> String) {
    let (label, style) = input::parameter_display(key);
    let format = match style {
        input::NumberStyle::Integer => integer,
        input::NumberStyle::Length => length,
        input::NumberStyle::Compact => compact,
    };
    (label, format)
}

fn op_time(op: &Op) -> Option<f64> {
    op.time.filter(|time| *time >= 0.0)
}

fn tab_detail(tabs: input::Tabs) -> String {
    let mut text = match tabs.count {
        Some(1) => "1 tab".into(),
        Some(count) => format!("{count} tabs"),
        None => "tabs".into(),
    };
    if let (Some(width), Some(height)) = (tabs.width, tabs.height) {
        text.push_str(&format!(" {} × {} mm", length(width), length(height)));
    }
    let placement = match tabs.placement.as_str() {
        "auto" => "auto evenly",
        "pick" => "picked positions",
        "typed" => "typed positions",
        "positions" => "explicit positions",
        placement => placement,
    };
    if !placement.is_empty() {
        text.push_str(&format!(", {placement}"));
    }
    text
}

fn strategy(op: &Op, include_tabs: bool) -> String {
    let p = &op.params;
    let mut items = Vec::new();
    if let Some(strategy) = p
        .text(P::Strategy)
        .filter(|s| Some(*s) != p.text(P::Pattern))
    {
        items.push(strategy.into());
    }
    if p.text(P::Pattern).is_some() || p.number(P::Angle).is_some() {
        items.push(join(
            [
                p.text(P::Pattern).unwrap_or("").into(),
                p.number(P::Angle)
                    .map_or_else(String::new, |v| format!("{}°", compact(v))),
            ],
            " ",
        ));
    }
    for name in [P::Linking, P::Direction] {
        if let Some(value) = p.text(name) {
            items.push(value.into());
        }
    }
    let allowances: Vec<_> = [(P::LeaveFloors, "floor"), (P::LeaveWalls, "wall")]
        .into_iter()
        .filter_map(|(key, face)| Some(format!("{} {face}", compact(p.number(key)?))))
        .collect();
    if !allowances.is_empty() {
        items.push(format!("leaves {}", allowances.join(" / ")));
    }
    if let Some(plunge) = p.number(P::Plunge) {
        items.push(format!("plunge {} mm/min", integer(plunge)));
    }
    // Show the active lead shapes, ignoring hidden exit settings when mirrored.
    let mut lead = |name: &str, [arc, sweep, line, perpendicular, vertical]: [P; 5]| {
        let positive = |key| p.number(key).filter(|v| *v > 0.0);
        // A quarter arc and a line along its tangent go without saying.
        let arc = positive(arc).map(|radius| {
            let sweep = p
                .number(sweep)
                .filter(|sweep| *sweep != 90.0)
                .map_or_else(String::new, |sweep| format!(" over {}°", compact(sweep)));
            format!("arc {} mm{sweep}", posted_length(radius, 3))
        });
        let square = if p.flag(perpendicular) {
            "perpendicular "
        } else {
            ""
        };
        let shape = match (arc, positive(line)) {
            (Some(arc), Some(line)) => {
                format!("{arc} with a {} mm {square}line", posted_length(line, 3))
            }
            (Some(arc), None) => arc,
            (None, Some(line)) => format!("{square}line {} mm", posted_length(line, 3)),
            // The linker requires a lateral component for a vertical arc.
            (None, None) => return,
        };
        items.push(format!("{name} {shape}"));
        if let Some(radius) = positive(vertical) {
            items.push(format!(
                "vertical {name} arc {} mm",
                posted_length(radius, 3)
            ));
        }
    };
    lead(
        "lead-in",
        [
            P::LeadInRadius,
            P::LeadInSweep,
            P::LeadInLine,
            P::LeadInPerpendicular,
            P::LeadInVertical,
        ],
    );
    if p.flag(P::LeadOutDifferent) {
        lead(
            "lead-out",
            [
                P::LeadOutRadius,
                P::LeadOutSweep,
                P::LeadOutLine,
                P::LeadOutPerpendicular,
                P::LeadOutVertical,
            ],
        );
    }
    if let Some(overlap) = p.number(P::LeadOverlap).filter(|v| *v > 0.0) {
        items.push(format!("overlap {} mm", posted_length(overlap, 3)));
    }
    if let Some(value) = p.number(P::Engagement) {
        items.push(format!("{} % engagement", compact(value)));
    }
    if let Some(value) = p.number(P::Ra) {
        items.push(format!("Ra {} µm", compact(value)));
    }
    // The cycle parameter may contain a named setting or an NC cycle word.
    if let Some(cycle) = p.text(P::Cycle) {
        items.push(match cycle {
            "peck" | "G83" => format!(
                "peck{} (G83)",
                p.number(P::Peck)
                    .map_or_else(String::new, |v| format!(" Q{}", compact(v)))
            ),
            "rigid" | "G33.1" => "rigid (G33.1)".into(),
            other => other.into(),
        });
    }
    if p.flag(P::GripLimit) {
        items.push("to grip limit".into());
    }
    if let Some(passes) = p.number(P::Passes) {
        items.push(format!(
            "{} {}",
            integer(passes),
            if passes == 1.0 { "pass" } else { "passes" }
        ));
    }
    if include_tabs {
        items.extend(p.tabs().map(tab_detail));
    }
    items.join(", ")
}

fn op_row(
    input: &ReportInput,
    i: usize,
    op: &Op,
    j: usize,
    lines: Option<(u64, u64)>,
    z: Cell,
    setup_tools: &BTreeSet<u32>,
) -> OpRow {
    let setup = &input.job.setups[i];
    let p = &op.params;
    let mut notes = Vec::new();
    let rotary_index = &op.readouts.rotary_index;
    if !rotary_index.is_empty() {
        let positions = rotary_index
            .iter()
            .map(|(joint, degrees)| {
                let decimal = format!("{degrees:.4}");
                let angle = decimal.trim_end_matches('0').trim_end_matches('.');
                let angle = if angle == "-0" { "0" } else { angle };
                format!("{joint}{angle}°")
            })
            .collect::<Vec<_>>()
            .join(", ");
        notes.push(Tagged::new("Index", positions));
    }
    for (key, param) in p.entries() {
        let (label, format) = field(key);
        if !param.valid() {
            let value = param.value();
            let setting = if value.is_null() {
                label.to_owned()
            } else {
                let unit = if param.unit().is_empty() {
                    String::new()
                } else {
                    format!(" {}", param.unit())
                };
                format!("{label} = {}{unit}", value_text(value, format))
            };
            notes.push(Tagged::new(
                "Invalid",
                format!("{setting}: {}", first(param.message(), "Value is invalid")),
            ));
        } else if param.overridden() {
            let mut setting = format!("{label} overridden");
            if !param.value().is_null() {
                setting = format!("{label} set to {}", value_text(param.value(), format));
            }
            if !param.calc().is_null() {
                setting.push_str(&format!(
                    ", calculated {}",
                    value_text(param.calc(), format)
                ));
            }
            notes.push(Tagged::new(
                "Override",
                join([sentence(&setting), param.message().into()], " "),
            ));
        }
    }
    let reason = readiness::op_note_text(op, &op.reason);
    let mut has_reach_note = reason.to_ascii_lowercase().contains("long reach");
    let status_note = matches!(
        op.status.as_str(),
        "uncertain" | "noTool" | "refused" | "blocked" | "skipped"
    );
    if status_note {
        notes.push(Tagged::new(
            if matches!(op.status.as_str(), "uncertain" | "skipped") {
                "Note"
            } else {
                "Fail"
            },
            if reason.is_empty() {
                op_status(&op.status).into()
            } else {
                format!("{}: {reason}", op_status(&op.status))
            },
        ));
    } else if !reason.is_empty() {
        notes.push(Tagged::new("Note", reason));
    }
    let calculator_notes = op
        .readouts
        .notes
        .iter()
        .chain(&op.calculation_notes)
        .map(|note| (check_tag(note.status(), "Note"), note.text()));
    let readiness_notes =
        readiness::targeted_operation_notes(&input.job, i, j).map(|text| ("Note", text));
    for (tag, text) in calculator_notes.chain(readiness_notes) {
        let text = readiness::op_note_text(op, text);
        if !text.is_empty() && !(tag == "Note" && sentence(text) == sentence(reason)) {
            has_reach_note |= text.to_ascii_lowercase().contains("long reach");
            let row = Tagged::new(tag, text);
            if !notes
                .iter()
                .any(|note| note.tag == row.tag && note.text == row.text)
            {
                notes.push(row);
            }
        }
    }
    let section = op_section(input, setup, i, op);
    if let Some(path) = section.and_then(|section| section.path_control.as_ref()) {
        let detail = match (path.mode.as_str(), path.tolerance_mm) {
            ("G64", Some(mm)) => format!("G64 P{mm} mm, Q0"),
            ("G61" | "G61.1", _) => path.mode.clone(),
            _ => "not set: the controller's own blending applies".into(),
        };
        notes.push(Tagged::new("Detail", format!("Path control {detail}")));
    }
    // Where the post read the program back, the speed and feed are what it
    // runs at; several read "Varies", with each named in a detail.
    // Too many to list read as their range.
    let mut programmed = |values: &[f64], range: Option<[f64; 2]>, what: &str, unit: &str| {
        let mut rendered = Vec::new();
        for value in values.iter().copied().map(integer) {
            if !rendered.contains(&value) {
                rendered.push(value);
            }
        }
        let text = match (range, rendered.as_slice()) {
            (_, []) => MISSING.into(),
            (None, [value]) => value.clone(),
            (range, _) => {
                let detail = match range {
                    Some(range) => {
                        let [slowest, fastest] = range.map(integer);
                        format!("Programmed {what} from {slowest} to {fastest} {unit}")
                    }
                    None => format!("Programmed {what} {} {unit}", rendered.join(", ")),
                };
                notes.push(Tagged::new("Detail", detail));
                "Varies".into()
            }
        };
        Cell {
            text,
            overridden: false,
            invalid: false,
        }
    };
    let rpm = match section.and_then(|section| section.spindle_speeds_rpm.as_deref()) {
        Some(speeds) => programmed(speeds, None, "spindle speeds", "rpm"),
        None => cell(p.get(P::Rpm), None, integer),
    };
    // An operation with no cutting move, as a drilling cycle, shows its feed.
    let feed = match section
        .and_then(|section| section.cut_feeds.as_ref())
        .filter(|feeds| !feeds.listed.is_empty())
    {
        Some(feeds) => programmed(
            &feeds.listed,
            feeds.range.filter(|_| feeds.more),
            "cutting feeds",
            "mm/min",
        ),
        None => cell(p.get(P::Feed), None, integer),
    };
    let tool = op_tool_numbers(section, tool_key(input, op).as_ref(), setup_tools)
        .iter()
        .map(|number| format!("T{number}"))
        .collect::<Vec<_>>()
        .join(" ");
    let tool = shown(&tool).to_owned();
    if let Some(reduction) = op.readouts.feed_reduction_pct.filter(|_| !has_reach_note) {
        let item = tool_for(input, op);
        let prefix = long_reach_ratio(item, stickout(op, item))
            .filter(|_| tool != MISSING)
            .map_or_else(String::new, |r| {
                format!("Long reach {tool} (L/D {}), ", length(r))
            });
        notes.push(Tagged::new(
            "Note",
            format!("{prefix}feeds reduced {} %", compact(reduction)),
        ));
    }
    if let Some(percent) = op.readouts.power_pct.filter(|p| *p > 85.0) {
        notes.push(Tagged::new(
            "Note",
            format!(
                "Estimated power is {} % of the machine limit",
                compact(percent)
            ),
        ));
    }
    if let Some(verify) = &input.verify {
        notes.extend(
            verify
                .problems
                .iter()
                .filter(|p| p.accepted && !readiness::leaves_stock(p) && for_op(p, setup, i, op))
                .map(|p| Tagged::new("Accepted", accepted_text(problem_text(p), p, true))),
        );
    }
    OpRow {
        n: op_number(op, j),
        name: shown(op_name(op)).into(),
        hint: strategy(op, setup.fixture != "plate"),
        tool,
        rpm,
        feed,
        ap: cell(p.get(P::Ap), None, length),
        ae: cell(p.get(P::Ae), None, length),
        z,
        lines: opt(lines, |(start, end)| format!("{start}–{end}")),
        time: opt(op_time(op), time),
        heights: OperationHeights::default(),
        rotary_index: rotary_index.clone(),
        notes,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Top,
    Bottom,
    Left,
    Right,
    Front,
    Back,
}

impl Side {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "front" => Some(Self::Front),
            "back" => Some(Self::Back),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Right => "right",
            Self::Front => "front",
            Self::Back => "back",
        }
    }
    fn normal(self) -> [i8; 3] {
        match self {
            Self::Top => [0, 0, 1],
            Self::Bottom => [0, 0, -1],
            Self::Left => [-1, 0, 0],
            Self::Right => [1, 0, 0],
            Self::Front => [0, -1, 0],
            Self::Back => [0, 1, 0],
        }
    }
    fn orient(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        match self {
            Self::Top | Self::Bottom => [x, y, z],
            Self::Left | Self::Right => [z, y, x],
            Self::Front | Self::Back => [x, z, y],
        }
    }
}

fn capital(value: &str) -> String {
    let mut chars = value.chars();
    chars
        .next()
        .map_or_else(String::new, |ch| ch.to_uppercase().chain(chars).collect())
}

fn dot(a: [i8; 3], b: [i8; 3]) -> i8 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn cross([a, b, c]: [i8; 3], [x, y, z]: [i8; 3]) -> [i8; 3] {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}

fn flip(previous: Side, next: Side, jaw_axis: Option<char>) -> (String, String, String) {
    let (from, to) = (previous.normal(), next.normal());
    let x = match previous {
        Side::Left => [0, 0, 1],
        Side::Right => [0, 0, -1],
        Side::Bottom if jaw_axis == Some('Y') => [-1, 0, 0],
        _ => [1, 0, 0],
    };
    let y = cross(from, x);
    if dot(from, to) == -1 {
        return match jaw_axis {
            Some('X') => (
                "flip about X".into(),
                "down".into(),
                "Flip about X: left end stays left, back edge comes to the front.".into(),
            ),
            Some('Y') => (
                "flip about Y".into(),
                "down".into(),
                "Flip about Y: front stays front, left end goes right.".into(),
            ),
            _ => (
                "flip 180°".into(),
                "down".into(),
                format!(
                    "Flip 180° to bring the {} face up. Confirm the axis from the fixture.",
                    next.name()
                ),
            ),
        };
    }

    let (axis, toward) = match (dot(to, x), dot(to, y)) {
        (1, _) => ('Y', "the left"),
        (-1, _) => ('Y', "the right"),
        (_, 1) => ('X', "the front"),
        _ => ('X', "the back"),
    };
    (
        format!("rotate 90° about {axis}"),
        format!("toward {toward}"),
        format!(
            "Rotate 90° about {axis} to bring the {} face up.",
            next.name()
        ),
    )
}

#[derive(Clone, Copy, Default)]
struct Piece {
    part: Option<Bounds>,
    stock: Option<Bounds>,
}

fn size(bounds: Bounds) -> [f64; 3] {
    std::array::from_fn(|i| bounds.max[i] - bounds.min[i])
}

fn bbox(size: [f64; 3]) -> Option<Bounds> {
    size.into_iter()
        .all(|v| v.is_finite() && v > 0.0)
        .then_some(Bounds {
            min: [0.0; 3],
            max: size,
        })
}

fn stock_piece(stock: &Stock, part_size: Option<[f64; 3]>) -> Piece {
    let part = part_size.and_then(bbox);
    let side = stock.sides.unwrap_or_default();
    let left = stock.per_side.left.unwrap_or(side);
    let right = stock.per_side.right.unwrap_or(side);
    let front = stock.per_side.front.unwrap_or(side);
    let back = stock.per_side.back.unwrap_or(side);
    let top = stock.top.unwrap_or_default();
    let bottom = stock.bottom.unwrap_or_default();
    let stock_box = match stock.mode.as_str() {
        "cylinder" => stock
            .diameter
            .zip(stock.height)
            .map(|(d, h)| [d, d, h])
            .and_then(bbox),
        "box" => stock.size.and_then(bbox),
        "offset" => part.and_then(|part| {
            let size = [
                part.max[0] + left + right,
                part.max[1] + front + back,
                part.max[2] + top + bottom,
            ];
            bbox(size).map(|_| Bounds {
                min: [-left, -front, -bottom],
                max: [part.max[0] + right, part.max[1] + back, part.max[2] + top],
            })
        }),
        _ => stock.size.and_then(bbox),
    };
    let part = if matches!(stock.mode.as_str(), "cylinder" | "box")
        || (stock.mode.is_empty() && stock.size.is_some())
    {
        part.zip(stock_box)
            .map(|(part, stock_box)| {
                let p = size(part);
                let s = size(stock_box);
                let min = [
                    (s[0] - p[0]) / 2.0,
                    (s[1] - p[1]) / 2.0,
                    stock.bottom.unwrap_or_default(),
                ];
                Bounds {
                    min,
                    max: std::array::from_fn(|i| min[i] + p[i]),
                }
            })
            .or(part)
    } else {
        part
    };
    Piece {
        part,
        stock: stock_box,
    }
}

fn setup_piece(job: &Job, setup: &Setup, index: usize, axis: Option<char>) -> Piece {
    let side = Side::parse(&setup.side);
    if index == 0 {
        let piece = stock_piece(&job.settings.stock, job.file.size);
        let Some(side) = side else { return piece };
        let transform = |bounds: Bounds| {
            let (a, b) = (bounds.min, bounds.max);
            let (min, max) = match side {
                Side::Top => (a, b),
                Side::Bottom if axis == Some('Y') => ([-b[0], a[1], -b[2]], [-a[0], b[1], -a[2]]),
                Side::Bottom => ([a[0], -b[1], -b[2]], [b[0], -a[1], -a[2]]),
                Side::Left => ([a[2], a[1], -b[0]], [b[2], b[1], -a[0]]),
                Side::Right => ([-b[2], a[1], a[0]], [-a[2], b[1], b[0]]),
                Side::Front => ([a[0], -b[2], -b[1]], [b[0], -a[2], -a[1]]),
                Side::Back => ([a[0], a[2], a[1]], [b[0], b[2], b[1]]),
            };
            Bounds { min, max }
        };
        return Piece {
            part: piece.part.map(transform),
            stock: piece.stock.map(transform),
        };
    }

    let part = job
        .file
        .size
        .map(|size| side.map_or(size, |side| side.orient(size)))
        .and_then(bbox);
    let stock = part.zip(setup.remaining_stock).and_then(|(part, extra)| {
        let [x, y, z] = size(part);
        let [ex, ey, ez] = extra;
        bbox([x + ex, y + ey, z + ez]).map(|_| Bounds {
            min: [-ex / 2.0, -ey / 2.0, 0.0],
            max: [x + ex / 2.0, y + ey / 2.0, z + ez],
        })
    });
    Piece { part, stock }
}

struct OriginWords {
    x: String,
    y: String,
    z: String,
    xy: String,
    short: String,
    stock_top: String,
    custom: String,
    zero: [Option<f64>; 3],
}

fn axis_position(bounds: Option<Bounds>, i: usize, selector: &str) -> Option<f64> {
    let bounds = bounds?;
    match selector {
        "min" => Some(bounds.min[i]),
        "max" => Some(bounds.max[i]),
        "center" => Some((bounds.min[i] + bounds.max[i]) / 2.0),
        _ => None,
    }
}

fn origin_words(
    origin: &Origin,
    piece: Piece,
    finished: bool,
    later: bool,
    native_frame: bool,
) -> OriginWords {
    let reference = match origin.reference.as_str() {
        "part" => "part",
        "stock" | "" => "stock",
        _ => MISSING,
    };
    let bounds = match reference {
        "part" => piece.part,
        "stock" => piece.stock,
        _ => None,
    };
    let suffix = if finished && reference == "part" {
        "(finished)".into()
    } else {
        format!("of {reference}")
    };
    let axis_words = |value: &str, min: &str, max: &str| match value {
        "min" => format!("{min} face {suffix}"),
        "max" => format!("{max} face {suffix}"),
        "center" => format!("centre {suffix}"),
        _ => MISSING.into(),
    };
    let x = axis_words(&origin.x, "left", "right");
    let y = axis_words(&origin.y, "front", "back");
    let (z, z_short, z_coordinate) = match origin.z.as_str() {
        "stockTop" if later => (
            "top of remaining stock",
            "remaining stock top",
            piece.stock.map(|b| b.max[2]),
        ),
        "stockTop" => ("top of stock", "stock top", piece.stock.map(|b| b.max[2])),
        "partTop" => ("top of part", "part top", piece.part.map(|b| b.max[2])),
        "bottom" if reference == "part" => (
            "bottom of part",
            "part bottom",
            piece.part.map(|b| b.min[2]),
        ),
        "bottom" => (
            "bottom of stock",
            "stock bottom",
            piece.stock.map(|b| b.min[2]),
        ),
        _ => (MISSING, MISSING, None),
    };
    let z_coordinate = if native_frame { Some(0.) } else { z_coordinate };
    let stock_top = piece
        .stock
        .zip(z_coordinate)
        .filter(|_| origin.z == "partTop")
        .map_or_else(String::new, |(stock, zero)| {
            format!("Stock top is Z {} mm.", signed(stock.max[2] - zero))
        });
    if let Some([x, y, z]) = origin.custom {
        let label = if native_frame {
            "in the STEP model".into()
        } else {
            format!("from {reference}")
        };
        let custom = format!("X{} Y{} Z{} {label}", signed(x), signed(y), signed(z));
        let zero = if native_frame {
            [Some(0.); 3]
        } else {
            std::array::from_fn(|i| bounds.map(|b| b.min[i] + [x, y, z][i]))
        };
        return OriginWords {
            x: MISSING.into(),
            y: MISSING.into(),
            z: MISSING.into(),
            xy: custom.clone(),
            short: custom.clone(),
            stock_top: String::new(),
            custom,
            zero,
        };
    }

    let x_short = match origin.x.as_str() {
        "min" => "left",
        "max" => "right",
        "center" => "centre",
        _ => "",
    };
    let y_short = match origin.y.as_str() {
        "min" => "front",
        "max" => "back",
        "center" => "centre",
        _ => "",
    };
    let xy = match (x_short, y_short) {
        ("centre", "centre") => format!("{reference} centre"),
        ("", "") => MISSING.into(),
        ("", _) | (_, "") => format!("X0 {x}, Y0 {y}"),
        (a, b) => format!("{reference} {b}-{a}"),
    };
    let short = if xy == MISSING && z == MISSING {
        MISSING.into()
    } else {
        format!("{xy}, Z0 {z_short}")
    };
    OriginWords {
        x,
        y,
        z: z.into(),
        xy,
        short,
        stock_top,
        custom: String::new(),
        zero: if native_frame {
            [Some(0.); 3]
        } else {
            [
                axis_position(bounds, 0, &origin.x),
                axis_position(bounds, 1, &origin.y),
                z_coordinate,
            ]
        },
    }
}

fn stock_detail(stock: &Stock) -> String {
    let sign = |value: f64| {
        if value >= 0.0 {
            format!("+{}", compact(value))
        } else {
            compact(value)
        }
    };
    match stock.mode.as_str() {
        "offset" => {
            let axes = [
                ("sides", stock.sides),
                ("left", stock.per_side.left),
                ("right", stock.per_side.right),
                ("front", stock.per_side.front),
                ("back", stock.per_side.back),
                ("top", stock.top),
                ("bottom", stock.bottom),
            ];
            let parts = join(
                axes.into_iter()
                    .filter_map(|(axis, value)| value.map(|v| format!("{} {axis}", sign(v)))),
                ", ",
            );
            if parts.is_empty() {
                String::new()
            } else {
                format!("part {parts} mm")
            }
        }
        "cylinder" => format!(
            "Ø {} × {} mm",
            opt(stock.diameter, length),
            opt(stock.height, length)
        ),
        "box" => "Box stock".into(),
        _ => String::new(),
    }
}

fn coolant(value: &str) -> (&str, &str) {
    match value {
        "flood" => ("Flood (M8)", "Flood coolant on."),
        "mist" => ("Mist (M7)", "Mist coolant on."),
        "air" => ("Air", "Air blast on."),
        "off" => ("Off (M9)", "Coolant off."),
        _ => (value, ""),
    }
}

fn tool_change_seconds(input: &ReportInput) -> Option<f64> {
    let selection = &input.job.settings.machine;
    let entry = input.machines.find(selection.id(|m| &m.id), |m| &m.id);
    selection
        .details()
        .and_then(|m| m.tool_change_time)
        .or_else(|| entry.and_then(|m| m.tool_change_time))
        .filter(|v| *v >= 0.0)
        .or_else(|| {
            input
                .job
                .setups
                .iter()
                .all(|setup| setup.tool_change_time.is_none())
                .then_some(8.)
        })
}

fn post_files(input: &ReportInput) -> &[input::ProgramFile] {
    current_post(input).map_or(&[], |post| &post.files)
}

fn post_split(input: &ReportInput) -> &str {
    let config = input
        .job
        .settings
        .post
        .details()
        .map_or("", |post| post.split.as_str());
    if !config.is_empty() {
        return config;
    }
    let files = post_files(input);
    if files.len() == 1 && files[0].setup.is_empty() && input.job.setups.len() > 1 {
        "single"
    } else if files.len() > 1 && files.len() == input.job.setups.len() {
        "perSetup"
    } else {
        ""
    }
}

fn post_ext(input: &ReportInput) -> String {
    let config = &input.job.settings.post;
    let explicit = config.details().map_or("", |post| post.ext.as_str());
    if !explicit.is_empty() {
        return if explicit.starts_with('.') {
            explicit.into()
        } else {
            format!(".{explicit}")
        };
    }
    if let Some(ext) = post_files(input)
        .iter()
        .find_map(|file| Path::new(&file.name).extension()?.to_str())
    {
        return format!(".{ext}");
    }
    if config.id(|post| &post.id) == "linuxcnc" {
        ".ngc".into()
    } else {
        String::new()
    }
}

fn setup_file<'a>(
    input: &'a ReportInput,
    setup: &Setup,
    index: usize,
) -> Option<&'a input::ProgramFile> {
    let files = post_files(input);
    files
        .iter()
        .find(|file| matching(&file.setup, setup, index))
        .or_else(|| {
            let index = if post_split(input) == "single" {
                0
            } else {
                index
            };
            files.get(index).filter(|file| file.setup.is_empty())
        })
}

fn unposted_reason<'a>(input: &'a ReportInput, setup: &Setup, index: usize) -> &'a str {
    if let Some(reason) = input
        .skipped_setups
        .get(&setup.id)
        .or_else(|| current_post(input)?.skipped_setups.get(&setup.id))
    {
        return reason;
    }
    if let Some(check) = current_post(input).and_then(|post| {
        post.checks.iter().find(|check| {
            check.status == "fail"
                && matching(&check.setup, setup, index)
                && !check.text.trim().is_empty()
        })
    }) {
        return &check.text;
    }
    if let Some(note) = input.job.readiness.blockers.iter().find(|note| {
        matches!(note, Note::Details(detail) if detail.targets().iter().any(|target| matching(&target.setup, setup, index)))
            && !note.text().trim().is_empty()
    }) {
        return note.text();
    }
    if current_post(input).is_some() {
        "No program was generated for this setup."
    } else {
        "No current post is available."
    }
}

fn setup_program(
    input: &ReportInput,
    file: Option<&input::ProgramFile>,
    index: usize,
    stem: &str,
) -> (String, String, String, String) {
    let config = input.job.settings.post.details();
    let single = post_split(input) == "single";
    let extension = post_ext(input);
    let name = file
        .map(|f| f.name.as_str())
        .filter(|name| !name.is_empty())
        .map_or_else(
            || {
                if current_post(input).is_none() && !stem.is_empty() {
                    format!("{stem}_setup{}{extension}", index + 1)
                } else {
                    MISSING.into()
                }
            },
            str::to_owned,
        );
    let program = file
        .map(|f| f.program.as_str())
        .filter(|program| !program.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            config.and_then(|p| {
                let first = shown(&p.program_number);
                if single || index == 0 {
                    return Some(first.into());
                }
                let digits = first.strip_prefix('O')?;
                let number = digits.parse::<u64>().ok()?.checked_add(index as u64)?;
                Some(format!("O{:0width$}", number, width = digits.len()))
            })
        })
        .unwrap_or_else(|| MISSING.into());
    (
        name,
        program,
        opt(file.and_then(|f| f.lines), |x| x.to_string()),
        opt(file.and_then(|f| f.bytes), |x| x.to_string()),
    )
}

fn fixture_list(items: &[input::Fixture], keepouts: bool) -> String {
    let list = items
        .iter()
        .filter(|item| (item.kind == "keepout") == keepouts)
        .map(|item| {
            let id = shown(&item.id);
            let name = if item.name.is_empty() {
                String::new()
            } else {
                format!(" {}", item.name)
            };
            let geometry = match (item.center, item.size, keepouts) {
                (Some([x, y]), Some([w, d]), true) => format!(
                    "X {}–{} Y {}–{} mm",
                    compact(x - w / 2.0),
                    compact(x + w / 2.0),
                    compact(y - d / 2.0),
                    compact(y + d / 2.0)
                ),
                (Some([x, y]), Some([w, d]), false) => format!(
                    "ctr({},{}) {}×{} h{} mm",
                    compact(x),
                    compact(y),
                    compact(w),
                    compact(d),
                    opt(fixture_height(item), compact)
                ),
                _ => MISSING.into(),
            };
            format!("{id}{name} {geometry}")
        })
        .collect::<Vec<_>>();
    if list.is_empty() {
        "None".into()
    } else {
        list.join(" · ")
    }
}

fn fixture_height(item: &input::Fixture) -> Option<f64> {
    item.height
        .or_else(|| item.z_max.zip(item.z_min).map(|(max, min)| max - min))
}

fn feature_geometry(feature: &input::Feature) -> Option<diagram::Feature> {
    let center = feature.center?;
    let geometry = match feature.kind.as_str() {
        "hole" => FeatureGeometry::Hole {
            center,
            diameter: feature.dia?,
        },
        // Both feature families are drawn as rectangles.
        "pocket" | "slot" => FeatureGeometry::Pocket {
            center,
            size: feature.size?,
        },
        "boss" | "island" => FeatureGeometry::Island {
            center,
            diameter: feature.dia?,
        },
        _ => return None,
    };
    Some(diagram::Feature {
        geometry,
        hidden: feature.hidden,
    })
}

fn sentence_run(program: &str, coolant_step: &str, safe: bool) -> String {
    if !safe {
        return "Hold this setup until the job is ready to run.".into();
    }
    let program = if program == MISSING {
        "the program"
    } else {
        program
    };
    join(
        [
            coolant_step.into(),
            format!("Run {program} with single block for the first tool."),
        ],
        " ",
    )
}

fn setup_page(
    input: &ReportInput,
    programs: &BTreeMap<&str, ProgramFacts>,
    index: usize,
    stem: &str,
    safe: bool,
) -> (SetupPage, Option<f64>) {
    let job = &input.job;
    let setup = &job.setups[index];
    let n = index + 1;
    let previous = index
        .checked_sub(1)
        .and_then(|i| Side::parse(&job.setups[i].side));
    let side = Side::parse(&setup.side);
    let fixtures = setup.fixtures.as_ref().unwrap_or(&job.fixtures);
    let vise = fixtures.vise.as_ref();
    let has_vise = vise.is_some() || setup.fixture == "vise";
    let axis = vise.and_then(|v| match v.axis.as_str() {
        "X" | "x" => Some('X'),
        "Y" | "y" => Some('Y'),
        _ => None,
    });
    let change = previous.zip(side).filter(|(a, b)| a != b).map(|(a, b)| {
        let rotation_axis = if !setup.operator_note.is_empty()
            && matches!(
                (a, b),
                (Side::Top, Side::Bottom) | (Side::Bottom, Side::Top)
            ) {
            Some('X')
        } else {
            axis
        };
        flip(a, b, rotation_axis)
    });
    let finished = setup
        .finished_faces
        .unwrap_or(index > 0 && change.is_some());
    let soft_jaws = finished;
    let entry_jaw_top = setup.entry_jaw_top;
    let parallels = setup.parallels.unwrap_or(vise.is_some());
    let grip = vise.and_then(|v| v.grip_depth);
    let jaw_width = vise.and_then(|v| v.jaw_width);
    let clamps = fixtures
        .items
        .iter()
        .filter(|item| item.kind == "clamp")
        .count();
    let wcs = shown(first(&setup.wcs, &job.settings.wcs)).to_owned();
    let native_frame = setup.stock_bounds.is_some() || setup.part_bounds.is_some();
    let piece = if native_frame {
        Piece {
            stock: setup.stock_bounds,
            part: setup.part_bounds,
        }
    } else {
        setup_piece(job, setup, index, axis)
    };
    let stock_size = setup.stock_size.or_else(|| piece.stock.map(size));
    let proud = entry_jaw_top
        .zip(piece.stock)
        .map(|(jaw_top, stock)| stock.max[2] - jaw_top)
        .or_else(|| stock_size.zip(grip).map(|(size, grip)| size[2] - grip));
    let origin = origin_words(
        setup.origin.as_ref().unwrap_or(&job.settings.origin),
        piece,
        finished,
        index > 0,
        native_frame,
    );
    let stock_bottom = piece
        .stock
        .zip(origin.zero[2])
        .map(|(stock, z0)| stock.min[2] - z0);
    // Grip depth measures up from the stock underside to the jaw top.
    let grip_limit = entry_jaw_top.or_else(|| {
        stock_bottom
            .zip(grip)
            .zip(piece.stock.map(size))
            .filter(|((_, grip), size)| *grip > 0.0 && *grip <= size[2])
            .map(|((bottom, grip), _)| bottom + grip)
    });
    let posted_file = setup_file(input, setup, index);
    let (file, program, lines, bytes) = setup_program(input, posted_file, index, stem);
    let posted_tools = current_post(input).and_then(|post| post.setup_tools.as_ref());
    let assignments = posted_tools
        .filter(|_| posted_file.is_some() || post_files(input).is_empty())
        .and_then(|setups| {
            setups
                .iter()
                .find(|posted| matching(&posted.setup, setup, index))
        });
    let setup_nc = posted_file
        .filter(|file| {
            !file.setup.is_empty() || post_split(input) != "single" || job.setups.len() == 1
        })
        .and_then(|file| programs.get(file.name.as_str()));
    let tools = if let Some(numbers) = posted_file.and_then(|file| file.tool_numbers.as_ref()) {
        numbers.iter().copied().collect()
    } else if let Some(program) = setup_nc {
        program.tool_numbers.clone()
    } else if let Some(posted) = assignments {
        posted.assignments.iter().map(|tool| tool.number).collect()
    } else if posted_file.is_some() {
        setup
            .ops
            .iter()
            .filter_map(|op| op_section(input, setup, index, op)?.tool_numbers.as_ref())
            .flatten()
            .copied()
            .collect()
    } else {
        BTreeSet::new()
    };
    let mut cut = None::<(f64, u32, &Op, String)>;
    let mut posted_cut = None;
    let mut changes = 0;
    let mut last = None;
    let mut total = 0.0;
    let mut all_timed = true;
    let mut ops = Vec::new();
    let mut disabled = Vec::new();
    for (j, op) in setup.ops.iter().enumerate() {
        if !op.enabled {
            disabled.push(format!("{} {}", op_number(op, j), shown(op_name(op))));
            continue;
        }
        if op.status == "skipped" {
            ops.push(op_row(
                input,
                index,
                op,
                j,
                None,
                cell(None, None, length),
                &tools,
            ));
            continue;
        }
        if let Some(key) = tool_key(input, op) {
            changes += usize::from(last.as_ref() != Some(&key));
            last = Some(key);
        }
        if let Some(seconds) = op_time(op) {
            total += seconds;
        } else {
            all_timed = false;
        }
        let section = op_section(input, setup, index, op);
        let lines = section.and_then(|s| s.start_line.zip(s.end_line));
        let raw_heights = section.zip(lines).and_then(|(section, (start, end))| {
            let program = programs.get(first(&section.file, &file))?;
            Some((
                program,
                usize::try_from(start).ok()?,
                usize::try_from(end).ok()?,
            ))
        });
        let bottom = section.and_then(|section| section.bottom_z_mm).or_else(|| {
            raw_heights.and_then(|(program, start, end)| program.bottom_z_mm(start, end))
        });
        let z_param = op.z_bottom_param().filter(|_| bottom.is_none());
        let z = bottom
            .or_else(|| z_param.and_then(|p| input::number(p.value())))
            .or_else(|| op.snapshot_z_bottom());
        let z_cell = bottom.map_or_else(
            || cell(z_param, z, length),
            |bottom| Cell {
                text: posted_length(bottom, 10),
                overridden: false,
                invalid: false,
            },
        );
        let mut row = op_row(input, index, op, j, lines, z_cell, &tools);
        if let Some(section) = section {
            row.heights = section.heights;
            row.heights.highest_rapid_z_mm = row.heights.highest_rapid_z_mm.or_else(|| {
                raw_heights.and_then(|(program, start, end)| program.highest_rapid_z_mm(start, end))
            });
            let heights = join(
                [
                    (
                        "Safe Z after tool change",
                        row.heights.safe_z_after_tool_change_mm,
                    ),
                    ("Highest clearance Z", row.heights.clearance_z_mm),
                    ("Highest retract Z", row.heights.retract_z_mm),
                    ("Highest rapid Z (program)", row.heights.highest_rapid_z_mm),
                ]
                .into_iter()
                .filter_map(|(label, z)| {
                    z.map(|z| format!("{label} {} mm", posted_length(z, 4).trim_end_matches(".0")))
                }),
                " · ",
            );
            if !heights.is_empty() {
                row.notes.insert(0, Tagged::new("Work Z", heights));
            }
        }
        if let Some(z) = z.filter(|_| !row.z.invalid) {
            let lowest_cut = if bottom.is_some() {
                &mut posted_cut
            } else {
                &mut cut
            };
            if lowest_cut
                .as_ref()
                .is_none_or(|(lowest, _, _, _)| *lowest > z)
            {
                *lowest_cut = Some((z, op_number(op, j), op, row.z.text.clone()));
            }
            if let Some(limit) = grip_limit.filter(|limit| {
                z < *limit && (op.profiles_contour() || op.params.flag(P::GripLimit))
            }) {
                row.notes.push(Tagged::new(
                    "Note",
                    format!("cuts below the grip limit by {} mm", length(limit - z)),
                ));
            }
        }
        let breakthrough = stock_bottom
            .filter(|_| op.checks_hole_breakthrough())
            .zip(bottom.or_else(|| op.snapshot_z_bottom()))
            .map(|(bottom, tip)| bottom - tip)
            .filter(|depth| *depth > 1e-6);
        if let Some(breakthrough) = breakthrough {
            // Round the required gap up so the displayed clearance never
            // puts the support on the tip's programmed deepest point.
            let gap = ((breakthrough * 10.0).floor() + 1.0) / 10.0;
            row.notes.push(Tagged::new(
                "Note",
                format!(
                    "Breakthrough {breakthrough:.3} mm below stock. Keep at least {} mm of clearance beneath the stock at the hole exits.",
                    length(gap)
                ),
            ));
        }
        ops.push(row);
    }
    if posted_tools.is_some() {
        changes = assignments.map_or(0, |setup| {
            setup
                .assignments
                .iter()
                .filter(|tool| tool.changes_tool)
                .count()
        });
    }
    let change_time = changes as f64 * tool_change_seconds(input).unwrap_or(0.);
    let total = setup
        .time
        .zip(setup.tool_change_time)
        .map(|(total, planned_change_time)| match posted_tools {
            Some(_) => total - planned_change_time + change_time,
            None => total,
        })
        .or_else(|| all_timed.then_some(total + change_time));

    let mut holding = if let Some(chuck) = &setup.chuck {
        if chuck.tailstock && chuck.sleeve.is_some() {
            "Chuck and OD sleeve"
        } else if chuck.tailstock {
            "Chuck and tailstock"
        } else {
            "Chuck"
        }
        .to_owned()
    } else if has_vise {
        let mut text = grip.map_or_else(
            || "Vise".into(),
            |grip| format!("Vise, grip {} mm", compact(grip)),
        );
        if soft_jaws && vise.is_some() {
            text.push_str(", soft jaws");
        }
        text
    } else if setup.fixture == "clamps" && clamps > 0 {
        String::new()
    } else {
        capital(&setup.fixture)
    };
    if clamps > 0 {
        if !holding.is_empty() {
            holding.push_str(", ");
        }
        holding.push_str(&format!(
            "{clamps} {}",
            if clamps == 1 { "clamp" } else { "clamps" }
        ));
    }
    let name = if setup.name.is_empty() {
        let side = capital(&setup.side);
        let fixture = if vise.is_some() {
            "vise"
        } else {
            &setup.fixture
        };
        join([side, fixture.into()], " · ")
    } else {
        setup.name.clone()
    };
    let side_up = shown(&capital(&setup.side)).to_owned();
    let side_with_flip = change.as_ref().map_or_else(
        || side_up.clone(),
        |(short, _, _)| format!("{side_up} ({short})"),
    );
    let axis = axis.map(|c| c.to_string());
    let mut vise_detail = if has_vise && grip.is_none() && jaw_width.is_none() {
        "Vise (grip depth and jaw width not set in the job)".into()
    } else if has_vise {
        let jaws = if soft_jaws { "Soft jaws" } else { "Jaws" };
        let direction = axis
            .as_ref()
            .map_or_else(String::new, |axis| format!(" along {axis}"));
        let width =
            jaw_width.map_or_else(String::new, |width| format!(", {} mm wide", compact(width)));
        let grip = grip.map_or_else(String::new, |grip| {
            format!(" Grip bottom {} mm.", length(grip))
        });
        format!("{jaws}{direction}{width}.{grip}")
    } else {
        MISSING.into()
    };
    if let Some(proud) = proud {
        vise_detail.push_str(&format!(" Stock stands {} mm proud.", length(proud)));
    }
    let mut deepest = posted_cut
        .or(cut)
        .map_or_else(String::new, |(_, n, op, z)| {
            format!("Z {z} mm (op {n}, {})", shown(first(&op.kind, op_name(op))))
        });
    for (j, op) in setup.ops.iter().enumerate().filter(|(_, op)| {
        op.enabled && op.status != "skipped" && op.params.flag(P::Through) && vise.is_some()
    }) {
        let range = op.params.detail::<[f64; 2]>(P::ParallelsClearX);
        if !deepest.is_empty() {
            deepest.push(' ');
        }
        deepest.push_str(&if let Some([a, b]) = range {
            format!(
                "Keep parallels clear of X {}–{} mm for op {}.",
                compact(a),
                compact(b),
                op_number(op, j)
            )
        } else {
            format!(
                "Check parallel clearance for through-drilling in op {}.",
                op_number(op, j)
            )
        });
    }
    let mut hold = vec![
        Fact::new("Work offset", &wcs, ""),
        Fact::new(
            "Touch off",
            if !setup.touch_off.is_empty() {
                setup.touch_off.clone()
            } else if origin.custom.is_empty() {
                format!("X0 {}\nY0 {}\nZ0 {}", origin.x, origin.y, origin.z)
            } else {
                origin.custom.clone()
            },
            &origin.stock_top,
        ),
        Fact::new(
            if index == 0 {
                "Stock"
            } else if native_frame {
                "Stock on entry"
            } else {
                "Size now"
            },
            opt(stock_size, |v| format!("{} mm", dimensions(v, compact))),
            "",
        ),
    ];
    if let Some(chuck) = &setup.chuck {
        let mut grip = chuck
            .grip
            .map(|mm| {
                let on = if chuck.grip_on == "existingBar" {
                    " on the existing bar"
                } else {
                    ""
                };
                format!("Grip {} mm{on}.", compact(mm))
            })
            .unwrap_or_default();
        if let Some(sleeve) = chuck.sleeve.as_ref().filter(|_| chuck.tailstock) {
            grip.push_str(&format!(
                " Opposite end in a {} mm OD sleeve over {} mm.",
                compact(sleeve.diameter),
                compact(sleeve.grip)
            ));
        }
        let zero = setup
            .chuck_centreline
            .as_ref()
            .map(|line| format!("{wcs} {line}."))
            .unwrap_or_default();
        hold.push(Fact::new("Rotary", &holding, join([grip, zero], " ")));
    }
    // Only the holding this setup uses: a vise, clamps, keep-outs.
    if has_vise {
        let warning = job.readiness.notes.iter().find_map(|note| match note {
            input::Note::Details(row)
                if row.kind == "vise_grip"
                    && row.targets().iter().any(|target| target.setup == setup.id) =>
            {
                Some(row.text.as_str())
            }
            _ => None,
        });
        hold.push(Fact::new("Vise", vise_detail, warning.unwrap_or_default()));
    }
    let label = if setup.chuck.is_some()
        || fixtures
            .items
            .iter()
            .any(|item| item.id.starts_with("auto-parallel-"))
    {
        "Fixtures"
    } else {
        "Clamps"
    };
    for (label, keepouts) in [(label, false), ("Keep-outs", true)] {
        if fixtures
            .items
            .iter()
            .any(|item| (item.kind == "keepout") == keepouts)
        {
            hold.push(Fact::new(
                label,
                fixture_list(&fixtures.items, keepouts),
                "",
            ));
        }
    }
    hold.push(Fact::new("Deepest cut", deepest, ""));
    let approach_z_mm = posted_file
        .and_then(|file| file.approach_z_mm)
        .or_else(|| setup_nc.and_then(|program| program.approach_z_mm));
    if let Some(z) = approach_z_mm {
        hold.push(Fact::new(
            "Approach Z",
            format!("{} mm", posted_length(z, 4).trim_end_matches(".0")),
            "First positioning traverse after the tool change.",
        ));
    }
    if posted_file.is_none() && assignments.is_none() {
        hold.push(Fact::new(
            "Program",
            format!(
                "Not posted: {}",
                sentence(unposted_reason(input, setup, index))
            ),
            "",
        ));
    }
    if setup.fixture == "plate" {
        hold.extend(
            setup
                .ops
                .iter()
                .enumerate()
                .filter(|(_, op)| op.enabled)
                .filter_map(|(j, op)| {
                    let tabs = op.params.tabs()?;
                    Some(Fact::new(
                        "Retention",
                        format!("{} (op {})", tab_detail(tabs), op_number(op, j)),
                        "",
                    ))
                }),
        );
    }

    let mut steps = Vec::new();
    if !tools.is_empty() {
        steps.push(format!(
            "Load {} at the stickouts on page 1.",
            tools
                .iter()
                .map(|number| format!("T{number}"))
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    let side_word = side.map_or_else(|| shown(&setup.side), |side| side.name());
    let parallels_words = if parallels { ", on parallels" } else { "" };
    let steps_title;
    if index == 0 {
        steps_title = "Before you start".into();
        if let Some(grip) = grip.filter(|_| side.is_some()) {
            steps.push(format!(
                "Clamp the blank {side_word} up, bottom {} mm in the jaws{parallels_words}.",
                compact(grip)
            ));
        } else if clamps > 0 && side.is_some() {
            steps.push(format!(
                "Clamp the blank {side_word} up with the {clamps} {} shown.",
                if clamps == 1 { "clamp" } else { "clamps" }
            ));
        }
    } else {
        if let Some((_, toward, turn)) = &change {
            steps_title = format!("Flip from setup {index}");
            if let Some(previous) = previous {
                steps.push(format!(
                    "Remove the part and deburr. The finished {} face goes {toward}.",
                    previous.name()
                ));
            }
            steps.push(first(&setup.operator_note, turn).into());
        } else {
            steps_title = format!("Re-fixture from setup {index}");
            steps.push(if !setup.operator_note.is_empty() {
                setup.operator_note.clone()
            } else if previous.zip(side).is_some() {
                "Remove the part and deburr. Re-fixture with the same side up.".into()
            } else {
                "Remove the part and deburr. Confirm which side is up before re-fixturing.".into()
            });
        }
        if let Some(grip) = grip {
            steps.push(format!(
                "Use {}{parallels_words}. Grip the bottom {} mm{}.",
                if soft_jaws { "soft jaws" } else { "the vise" },
                length(grip),
                if finished {
                    " of the finished walls"
                } else {
                    ""
                }
            ));
        } else if clamps > 0 && side.is_some() {
            steps.push(format!(
                "Secure the part {side_word} up using the clamps shown."
            ));
        }
    }
    if !setup.touch_off.is_empty() && wcs != MISSING {
        steps.push(format!("Set {wcs}. {}.", setup.touch_off));
        if !origin.stock_top.is_empty() {
            steps.push(origin.stock_top.clone());
        }
    } else if wcs != MISSING
        && (!origin.custom.is_empty()
            || [&origin.x, &origin.y, &origin.z]
                .into_iter()
                .all(|v| v != MISSING))
    {
        let reference = if origin.custom.is_empty() {
            format!("X0 {}, Y0 {}, Z0 {}", origin.x, origin.y, origin.z)
        } else {
            origin.custom.clone()
        };
        steps.push(format!("Set {wcs}: {reference}."));
        if !origin.stock_top.is_empty() {
            steps.push(origin.stock_top.clone());
        }
    }
    if index == 0 {
        steps.push(sentence_run(
            &program,
            coolant(&job.settings.coolant).1,
            safe && posted_file.is_some(),
        ));
    } else {
        if let Some(h) = grip_limit.map(|limit| -limit) {
            steps.push(join(
                [
                    format!(
                        "Check: Z0 is {} mm {} the jaw tops.",
                        length(h.abs()),
                        if h < 0.0 { "below" } else { "above" }
                    ),
                    piece.part.map_or_else(String::new, |p| {
                        let label = if native_frame {
                            "Target thickness"
                        } else {
                            "Final thickness"
                        };
                        format!("{label} {} mm.", length(size(p)[2]))
                    }),
                ],
                " ",
            ));
        }
    }

    let to_wcs = |bounds: Bounds| {
        let zero = origin.zero.map(|coord| coord.unwrap_or(0.0));
        Bounds {
            min: std::array::from_fn(|i| bounds.min[i] - zero[i]),
            max: std::array::from_fn(|i| bounds.max[i] - zero[i]),
        }
    };
    let geom_fixtures = fixtures
        .items
        .iter()
        .filter_map(|item| {
            Some(diagram::Fixture {
                id: &item.id,
                center: item.center?,
                size: item.size?,
                height: fixture_height(item),
                keep_out: item.kind == "keepout",
            })
        })
        .collect();
    let geom_features = setup
        .features
        .iter()
        .chain(job.features.iter().filter(|feature| {
            matching(&feature.setup, setup, index) || (feature.setup.is_empty() && index == 0)
        }))
        .filter_map(feature_geometry)
        .collect();
    let drawing = diagram::draw(&DiagramInput {
        setup: n,
        stock: piece.stock.map(to_wcs),
        part: piece.part.map(to_wcs),
        vise: axis.as_deref().and_then(|axis| {
            Some(diagram::Vise {
                axis: axis.chars().next()?,
                jaw_width: vise?.jaw_width?,
                grip,
                soft_jaws,
            })
        }),
        parallels,
        origin_known: origin.zero.iter().all(Option::is_some),
        wcs: &wcs,
        origin_xy: &origin.xy,
        origin_z: if origin.custom.is_empty() {
            &origin.z
        } else {
            &origin.custom
        },
        fixtures: geom_fixtures,
        features: geom_features,
        lowest_side_cut: grip_limit,
    });
    let has_overrides = ops
        .iter()
        .any(|op| op.notes.iter().any(|note| note.tag == "Override"));
    (
        SetupPage {
            n,
            name: shown(&name).into(),
            side: side_with_flip,
            holding: shown(&holding).into(),
            wcs,
            origin: origin.short,
            file,
            program,
            lines,
            bytes,
            time: opt(total, time),
            changes,
            tools,
            approach_z_mm,
            steps_title,
            steps,
            hold,
            workholding_adequacy: setup.workholding_adequacy.clone(),
            top_svg: drawing.top,
            front_svg: drawing.front,
            caption: drawing.caption,
            ops,
            disabled,
            has_overrides,
        },
        total,
    )
}

fn facts(input: &ReportInput, tools: &[ToolRow], total: &str, changes: usize) -> Vec<Fact> {
    let job = &input.job;
    let material = &job.settings.material;
    let material_id = material.id(|m| &m.id);
    let material_name = material.details().map_or("", |m| &m.name);
    let material_catalog = input
        .materials
        .find(material_id, |m| &m.id)
        .map_or("", |m| &m.name);
    let machine = &job.settings.machine;
    let machine_id = machine.id(|m| &m.id);
    let machine_explicit = machine.details();
    let machine_catalog = input.machines.find(machine_id, |m| &m.id);
    let machine_name = first(
        machine_explicit.map_or("", |m| &m.name),
        first(machine_catalog.map_or("", |m| &m.name), machine_id),
    );
    let power = machine_explicit
        .and_then(|m| m.power_kw)
        .or_else(|| machine_catalog.and_then(|m| m.power_kw));
    let rpm_min = machine_explicit
        .and_then(|m| m.rpm_min)
        .or_else(|| machine_catalog.and_then(|m| m.rpm_min));
    let rpm_max = machine_explicit
        .and_then(|m| m.rpm_max)
        .or_else(|| machine_catalog.and_then(|m| m.rpm_max));
    let post = &job.settings.post;
    let post_id = post.id(|p| &p.id);
    let post_name = first(
        post.details().map_or("", |p| &p.name),
        if post_id == "linuxcnc" {
            "LinuxCNC"
        } else {
            post_id
        },
    );
    let split = match post_split(input) {
        "perSetup" => "one file per setup",
        "single" => "one file for the job",
        mode => mode,
    };
    let piece = stock_piece(&job.settings.stock, job.file.size);
    let stock_size = job
        .setups
        .first()
        .and_then(|setup| setup.stock_size)
        .or_else(|| piece.stock.map(size))
        .map(|size| dimensions(size, compact));
    vec![
        Fact::new(
            "Material",
            first(material_name, first(material_catalog, material_id)),
            "",
        ),
        Fact::new(
            "Machine",
            machine_name,
            join(
                [
                    power.map_or_else(String::new, |v| format!("{} kW", length(v))),
                    if rpm_min.is_some() || rpm_max.is_some() {
                        format!("{}–{} rpm", opt(rpm_min, integer), opt(rpm_max, integer))
                    } else {
                        String::new()
                    },
                ],
                " · ",
            ),
        ),
        Fact::new(
            "Post",
            post_name,
            join([post_ext(input), split.into()], " · "),
        ),
        Fact::new(
            "Coolant",
            coolant(&job.settings.coolant).0,
            job.readiness
                .notes
                .iter()
                .find_map(|note| match note {
                    Note::Details(details) if details.kind == "coolant_fallback" => {
                        Some(note.text())
                    }
                    _ => None,
                })
                .unwrap_or_default(),
        ),
        Fact::new(
            "Stock",
            stock_size
                .as_ref()
                .map_or_else(|| MISSING.into(), |s| format!("{s} mm")),
            stock_detail(&job.settings.stock),
        ),
        Fact::new(
            "Stock blank",
            &job.settings.stock.blank,
            stock_size.map_or_else(String::new, |s| format!("check: ≥ {s} mm")),
        ),
        Fact::new(
            "Cycle time",
            total,
            tool_change_seconds(input).map_or_else(
                || "Tool change duration unavailable".into(),
                |seconds| {
                    format!(
                        "incl. {changes} tool {} × {} s",
                        if changes == 1 { "change" } else { "changes" },
                        compact(seconds)
                    )
                },
            ),
        ),
        Fact::new(
            "Tools",
            format!(
                "{} {}",
                tools.len(),
                if tools.len() == 1 { "tool" } else { "tools" }
            ),
            tools
                .iter()
                .map(|t| t.tool.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        ),
    ]
}

/// Timestamp for a report generated at the current local minute.
pub fn generated_at() -> String {
    Local::now().format("%Y-%m-%d %H:%M").to_string()
}

/// Derive all report values from the snapshots in program order.
pub fn build_model(input: &ReportInput) -> SheetModel {
    let job = &input.job;
    let file = &job.file.name;
    let basename = file.rsplit(['/', '\\']).next().unwrap_or("");
    let stem = Path::new(basename)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    let (mut checks, warnings) = readiness::checks(input);
    let holds = holds::holds(input);
    let status = status(input, &holds, &mut checks);
    readiness::cap_checks(&mut checks);
    let programs = input
        .programs
        .iter()
        .map(|(name, text)| {
            let readback = interpret_with_block_trace(text, &Default::default());
            (name.as_str(), extract_program_facts(text, &readback))
        })
        .collect();
    let (setups, times): (Vec<_>, Vec<_>) = (0..job.setups.len())
        .map(|i| setup_page(input, &programs, i, stem, status.runs()))
        .unzip();
    let total_time = opt(
        (!times.is_empty())
            .then(|| times.into_iter().sum::<Option<f64>>())
            .flatten(),
        time,
    );
    let total_changes = setups.iter().map(|s| s.changes).sum();
    let total_ops = setups.iter().map(|s| s.ops.len()).sum();
    let tools = tool_rows(input, &setups);
    let mut program_list = Vec::new();
    for program in setups.iter().map(|s| &s.program).filter(|p| *p != MISSING) {
        if !program_list.contains(&program) {
            program_list.push(program);
        }
    }
    let short_program = program_list.first().map_or(MISSING, |p| p.as_str());
    let rev = opt(job.rev, |r| r.to_string());
    let footer = format!(
        "{} · {short_program} · rev {rev}{}",
        shown(stem),
        if status.class == "ok" {
            String::new()
        } else {
            format!(" · {}", status.label)
        }
    );
    let programs = program_list
        .into_iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let mut sha = job.file.sha256.chars().collect::<Vec<_>>();
    if sha.len() > 8 {
        sha = [sha[..4].to_vec(), vec!['…'], sha[sha.len() - 4..].to_vec()].concat();
    }
    let facts = facts(input, &tools, &total_time, total_changes);
    // Each finding once, however many rows refer to it.
    let mut listed = BTreeSet::new();
    let findings = input
        .verify
        .as_ref()
        .filter(|verify| verification_is_current(verify, job.rev))
        .into_iter()
        .flat_map(|verify| &verify.problems)
        .filter(|problem| !readiness::leaves_stock(problem))
        .filter_map(|problem| problem.finding_evidence.as_ref())
        .chain(
            job.readiness
                .notes
                .iter()
                .filter_map(|note| match note {
                    crate::input::Note::Details(note) => Some(note.targets()),
                    crate::input::Note::Text(_) => None,
                })
                .flatten()
                .filter_map(crate::input::NoteTarget::finding_evidence),
        )
        .filter(|evidence| listed.insert(evidence.id.as_str()))
        .cloned()
        .collect();
    SheetModel {
        stem: stem.into(),
        file: shown(file).into(),
        part_size: opt(job.file.size, |s| format!("{} mm", dimensions(s, length))),
        programs: shown(&programs).into(),
        rev,
        sha: shown(&sha.into_iter().collect::<String>()).into(),
        generated_at: if input.generated_at.is_empty() {
            generated_at()
        } else {
            input.generated_at.clone()
        },
        status,
        holds,
        facts,
        tools,
        tool_length_note: current_post(input)
            .and_then(|post| post.setup_tools.as_ref())
            .map(|_| "G43 uses the H registers listed for each cutter."),
        checks,
        warnings,
        findings,
        pages: setups.len() + 1,
        setups,
        total_time,
        total_changes,
        total_ops,
        footer,
    }
}

#[cfg(test)]
mod tests;
