//! Lowering and posting one setup's program.

use std::{
    collections::BTreeMap,
    sync::{Arc, atomic::Ordering},
};

use chipwise_cam::{
    Part, Planned, SetupProgram,
    chain::{self, ChainError},
    traces::input_key,
};
use chipwise_post::{WorkOffset, tcp};
use serde_json::{Value, json};

use crate::{
    program::{LoweredSetup, LoweringEvidence, has_collision},
    setup_context::SetupContext,
};

mod traces;
pub(crate) use traces::PostingTraces;

pub fn lookup(id: &str) -> Result<Box<dyn tcp::Dialect>, String> {
    tcp::lookup(id).ok_or_else(|| format!("Unknown postprocessor {id}"))
}

pub fn tcp_options(planned: &Planned, options: Option<&Value>) -> Result<tcp::Options, String> {
    let options = options
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| error.to_string())?;
    resolved_options(planned, options.unwrap_or_default())
}

pub(crate) fn resolved_options(
    planned: &Planned,
    mut options: tcp::Options,
) -> Result<tcp::Options, String> {
    let saved = &planned.effective_post_options;
    if saved.units != "mm" {
        return Err("TCP posting requires millimetres".into());
    }
    if saved.tool_change_policy == chipwise_post::ToolChangePolicy::Preloaded {
        return Err("TCP posting requires controller-managed tool changes".into());
    }
    options.air_via_m7 = saved.air_via_m7;
    options.path_mode.get_or_insert(saved.path_mode);
    options
        .blend_tolerance_mm
        .get_or_insert(saved.blend_tolerance);
    Ok(options)
}

/// Options as `dialect` applies them: only LinuxCNC TCP blends.
pub fn for_dialect(dialect: &dyn tcp::Dialect, options: &tcp::Options) -> tcp::Options {
    let mut options = options.clone();
    if dialect.id() != "linuxcnc-tcp" && options.path_mode == Some(chipwise_post::PathMode::Blend) {
        options.path_mode = Some(chipwise_post::PathMode::Off);
    }
    options
}

pub fn post_work_offset(planned: &Planned, program: &SetupProgram) -> Result<WorkOffset, String> {
    planned
        .effective_post_options
        .work_offset
        .or_else(|| serde_json::from_value::<WorkOffset>(json!(program.work_offset)).ok())
        .ok_or_else(|| format!("Unknown work offset {}", program.work_offset))
}

/// Post a setup, reusing a verified replay lowering when its current motion,
/// stock reads and requested post options still match.
pub fn post_setup_reusing(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
    header: PostHeader<'_>,
    replayed: Option<&Lowering>,
) -> Result<tcp::Posted, ChainError> {
    post_lowered_setup(
        part, planned, program, dialect, options, header, None, replayed, None, post_fresh,
    )
    .map(|(posted, _)| posted)
}

/// Only the built-in lookup can choose the dialect for an export hit.
/// Re-resolve lowering, certification and headers before consulting replay.
pub(crate) fn export_setup(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    options: &tcp::Options,
    header: PostHeader<'_>,
    replayed: Option<&Lowering>,
    traces: &PostingTraces,
) -> Result<Arc<traces::Export>, ChainError> {
    let dialect = lookup(&planned.job.postprocessor)?;
    post_lowered_setup(
        part,
        planned,
        program,
        dialect.as_ref(),
        options,
        header,
        None,
        replayed,
        None,
        |lowering, input| traces.export(lowering, input),
    )
    .map(|(export, _)| export)
}

/// Why lowering or posting `program` failed, as an error finding on its
/// setup and, where the layer that failed names one, on its toolpath.
pub fn failure_finding(error: &ChainError, program: &SetupProgram) -> chipwise_finding::Finding {
    let mut finding = error.finding();
    finding.setup = Some(program.setup.clone());
    if finding.op.is_none() {
        finding.op = match error {
            ChainError::Lowering(lowering) => lowering.operation(),
            _ => None,
        }
        .and_then(|index| program.toolpaths.get(index))
        .map(|path| path.op.0.clone());
    }
    finding
}

/// A setup lowered and certified for one post and its requested options.
/// Lowering certifies blends against the stock, the slowest part of posting,
/// so an export with the replay's options reuses the replay's lowering.
/// Its lowered setup cannot be replaced: the evidence names it.
#[derive(Clone)]
pub struct Lowering {
    pub(crate) setup: Arc<LoweredSetup>,
    pub(crate) evidence: Arc<LoweringEvidence>,
    dialect: &'static str,
    certified: tcp::Options,
}

impl Lowering {
    /// The lowered setup.
    pub fn setup(&self) -> &Arc<LoweredSetup> {
        &self.setup
    }

    /// Post options with the per-operation blend caps this lowering certified.
    pub fn certified(&self) -> &tcp::Options {
        &self.certified
    }

    /// The post this lowering was certified for.
    pub fn dialect(&self) -> Result<Box<dyn tcp::Dialect>, String> {
        lookup(self.dialect)
    }
}

pub struct PostHeader<'a> {
    pub number: u32,
    /// A line for the program's header, such as a part number or a note.
    pub comment: Option<&'a str>,
    /// The host's name for an operation, by id. An operation without one
    /// is named by its id.
    pub operation_names: &'a BTreeMap<String, String>,
}

pub fn post_setup_with_lowering(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
    header: PostHeader<'_>,
) -> Result<(tcp::Posted, Arc<LoweredSetup>), ChainError> {
    post_lowered_setup(
        part, planned, program, dialect, options, header, None, None, None, post_fresh,
    )
    .map(|(posted, lowering)| (posted, lowering.setup))
}

/// Post a setup program for replay with the default export options. Preview
/// strategies post here too: replay shows them, only their export is blocked.
/// `memo` spares certifying again the blending of operations and the
/// repositions it has answered for before.
pub fn post_setup_for_replay(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    operation_names: &BTreeMap<String, String>,
    canceled: &std::sync::atomic::AtomicBool,
    memo: Option<&crate::replay::ReplayMemo>,
) -> Result<(tcp::Posted, Lowering), ChainError> {
    post_setup_for_replay_shared(part, planned, program, operation_names, canceled, memo)
        .map(|((posted, _), lowering)| (Arc::unwrap_or_clone(posted), lowering))
}

/// [post_setup_for_replay] sharing the program with the posting store,
/// with the content key of all the program's inputs when reuse is on.
pub(crate) fn post_setup_for_replay_shared(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    operation_names: &BTreeMap<String, String>,
    canceled: &std::sync::atomic::AtomicBool,
    memo: Option<&crate::replay::ReplayMemo>,
) -> Result<((Arc<tcp::Posted>, Option<[u8; 32]>), Lowering), ChainError> {
    let memo = memo.filter(|memo| memo.is_enabled());
    let dialect = lookup(&planned.job.postprocessor)?;
    let options = tcp_options(planned, None)?;
    let number = program_number(
        planned.effective_post_options.program_number,
        setup_index(planned, program),
    )?;
    post_lowered_setup(
        part,
        planned,
        program,
        dialect.as_ref(),
        &options,
        PostHeader {
            number,
            comment: None,
            operation_names,
        },
        Some(canceled),
        None,
        memo,
        |lowering, input| {
            if canceled.load(Ordering::Relaxed) {
                return Err(ChainError::Lowering(
                    chipwise_kinematics::LoweringError::Canceled,
                ));
            }
            match memo {
                Some(memo) => memo.postings.post(lowering, input),
                None => post_fresh(lowering, input).map(|posted| (Arc::new(posted), None)),
            }
        },
    )
}

/// Identity of a posted program's machine instructions: its NC text without
/// comments, which carry only names, notes and review records.
pub fn program_identity(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for line in text.lines() {
        let mut code = String::with_capacity(line.len());
        let mut depth = 0usize;
        for character in line.chars() {
            match character {
                ';' if depth == 0 => break,
                '(' => depth += 1,
                ')' if depth > 0 => depth -= 1,
                _ if depth == 0 => code.push(character),
                _ => {}
            }
        }
        let code = code.trim();
        if !code.is_empty() {
            hash.update(code.as_bytes());
            hash.update(b"\n");
        }
    }
    format!("{:x}", hash.finalize())
}

/// A comment for the program header as one line: no parentheses to close
/// the header's comment early, at most 80 characters, none when blank.
fn header_comment(text: &str) -> Option<String> {
    let line = text.replace(['(', ')', '\n', '\r'], " ");
    let line: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = line.chars().take(80).collect();
    (!line.is_empty()).then_some(line)
}

#[allow(clippy::too_many_arguments)]
fn post_lowered_setup<P>(
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
    PostHeader {
        number,
        comment,
        operation_names,
    }: PostHeader<'_>,
    canceled: Option<&std::sync::atomic::AtomicBool>,
    replayed: Option<&Lowering>,
    memo: Option<&crate::replay::ReplayMemo>,
    post: impl FnOnce(&Lowering, chain::PostInput<'_>) -> Result<P, ChainError>,
) -> Result<(P, Lowering), ChainError> {
    if has_collision(planned, &program.setup) {
        return Err("Resolve the toolpath collision before posting.".into());
    }
    let mut options = for_dialect(dialect, options);
    let previous = replayed.filter(|prior| prior.dialect == dialect.id());
    let (setup, evidence) = LoweredSetup::for_output(
        part,
        planned,
        program,
        &mut options,
        canceled,
        memo,
        previous,
    )?;
    let setup = Arc::new(setup);
    let lowering = Lowering {
        evidence: Arc::new(evidence),
        setup,

        dialect: dialect.id(),
        certified: options,
    };
    let options = lowering.certified.clone();
    let lowered = &*lowering.setup;
    let work_offset = post_work_offset(planned, program)?;
    let names = program
        .toolpaths
        .iter()
        .map(|path| {
            let id = &path.op.0;
            (id.clone(), operation_names.get(id).unwrap_or(id).clone())
        })
        .collect();
    let mut comments = vec![format!("Program O{number}")];
    comments.extend(comment.and_then(header_comment));
    comments.push(format!("Work offset = {}", work_offset.code()));
    if options.g28 {
        comments.push(
            "Requires G28 Z set above the setup for the longest tool. M6 must leave Z retracted."
                .into(),
        );
    }
    if let Some(context) = SetupContext::find(planned, &program.setup) {
        comments.extend(context.operator_note(work_offset.code()));
        comments.push(context.touch_off());
        if let Some([x, y, z]) = context.stock_size() {
            comments.push(format!("Stock = {x:.2} x {y:.2} x {z:.2} mm"));
        }
        if let Some(z) = context.entry_jaw_top() {
            let direction = if z > 0.0 { "below" } else { "above" };
            comments.push(format!("Z0 is {:.1} mm {direction} the jaw tops", z.abs()));
        }
    }
    let posted = post(
        &lowering,
        chain::PostInput {
            dialect,
            options: &options,
            assignments: &lowered.assignments,
            operation_names: &names,
            work_offset,
            header_comments: &comments,
        },
    )?;
    Ok((posted, lowering))
}

// The wire representation omits three options supplied by the CAM host.
pub(super) fn options_key(options: &tcp::Options) -> Option<[u8; 32]> {
    input_key(&(
        options,
        &options.exact_operations,
        &options.operation_blend_caps_mm,
        options.air_via_m7,
    ))
}

fn post_fresh(lowering: &Lowering, input: chain::PostInput<'_>) -> Result<tcp::Posted, ChainError> {
    chain::post(&lowering.setup.lowering, input)
}

pub fn setup_index(planned: &Planned, setup: &SetupProgram) -> usize {
    planned
        .job
        .setups
        .iter()
        .position(|item| item.id == setup.setup)
        .expect("planned setup")
}

pub fn program_number(base: Option<u32>, setup_index: usize) -> Result<u32, String> {
    u32::try_from(setup_index)
        .ok()
        .and_then(|index| base.unwrap_or(DEFAULT_PROGRAM_NUMBER).checked_add(index))
        .ok_or_else(|| "Program number is too high for multiple setups".into())
}

const DEFAULT_PROGRAM_NUMBER: u32 = 1001;

pub fn program_file_name(stem: &str, extension: &str, setup_index: Option<usize>) -> String {
    match setup_index {
        Some(index) => format!("{stem}-setup{}.{extension}", index + 1),
        None => format!("{stem}.{extension}"),
    }
}

pub fn clean_stem(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{header_comment, options_key};
    use chipwise_post::tcp;

    #[test]
    fn posting_key_includes_runtime_options_and_exact_float_bits() {
        let mut options = tcp::Options::default();
        let base = options_key(&options).unwrap();
        options.air_via_m7 = true;
        assert_ne!(options_key(&options).unwrap(), base);
        options.air_via_m7 = false;
        options.exact_operations.insert("drill".into());
        assert_ne!(options_key(&options).unwrap(), base);
        options.exact_operations.clear();
        options
            .operation_blend_caps_mm
            .insert("finish".into(), -0.0);
        let negative = options_key(&options).unwrap();
        options.operation_blend_caps_mm.insert("finish".into(), 0.0);
        assert_ne!(options_key(&options).unwrap(), negative);
        options
            .operation_blend_caps_mm
            .insert("finish".into(), f64::NAN);
        assert!(options_key(&options).is_none());
    }

    /// A header comment is one line that cannot end the header's comment.
    #[test]
    fn a_header_comment_is_one_safe_line() {
        assert_eq!(
            header_comment("Bracket (rev B)\nqty 4").as_deref(),
            Some("Bracket rev B qty 4")
        );
        assert_eq!(header_comment("   "), None);
        assert_eq!(
            header_comment(&"x".repeat(100)).map(|line| line.len()),
            Some(80)
        );
    }

    /// A refusal to lower or post is the failing layer's own finding, on
    /// its setup and on the toolpath the layer names by index; a reason no
    /// layer locates keeps its words only as detail.
    #[test]
    fn a_refusal_is_a_finding_on_its_setup_and_the_toolpath_it_names() {
        use chipwise_cam::{SetupProgram, ValidatedToolpath, chain::ChainError};
        use chipwise_finding::{Class, code};
        use chipwise_kinematics::LoweringError;
        use chipwise_toolpath::{
            MachineEvent, OpId, Span, ToolId, Toolpath, ValidateOptions, ValidationCode,
            ValidationError,
        };

        let path = |op: &str| {
            let path = Toolpath {
                op: OpId(op.into()),
                tool: ToolId("t1".into()),
                spans: vec![Span::Event(MachineEvent::Comment(op.into()))],
                tolerance: Default::default(),
            };
            ValidatedToolpath::restore(path, &ValidateOptions::default()).unwrap()
        };
        let program = SetupProgram {
            setup: "top".into(),
            work_offset: "G54".into(),
            toolpaths: [path("face"), path("pocket")].into_iter().collect(),
            allowances: Default::default(),
            authorized_removal: Default::default(),
            omitted: Default::default(),
            rotary_indexes: Default::default(),
            incoming_stock: Default::default(),
            stock_before: Default::default(),
            entry_stock: None,
        };
        let invalid = |op| {
            ChainError::Lowering(LoweringError::InvalidToolpath {
                op,
                error: Box::new(ValidationError {
                    code: ValidationCode::EmptySpans,
                    span: None,
                    item: None,
                    location: None,
                    message: "no spans".into(),
                }),
            })
        };
        let finding = super::failure_finding(&invalid(1), &program);
        assert_eq!(finding.code.as_str(), "lower.invalid_toolpath");
        assert_eq!(finding.setup.as_deref(), Some("top"));
        assert_eq!(finding.op.as_deref(), Some("pocket"));
        assert!(finding.blocks_post());
        // An index past the program names no toolpath rather than a wrong one.
        assert_eq!(super::failure_finding(&invalid(2), &program).op, None);

        let input = ChainError::Input("Tool t9 has no tool number".into());
        let finding = super::failure_finding(&input, &program);
        assert_eq!(finding.code, code::NOT_POSTED);
        assert_eq!(finding.class, Class::Unsupported);
        assert_eq!(finding.setup.as_deref(), Some("top"));
        assert_eq!(finding.op, None);
        assert_eq!(finding.detail.as_deref(), Some("Tool t9 has no tool number"));
        assert!(finding.blocks_post());
        // Rewording the reason keeps the finding's identity.
        let reworded = ChainError::Input("Tool t9: no number".into());
        assert_eq!(
            super::failure_finding(&reworded, &program).id(),
            finding.id()
        );
    }
}
