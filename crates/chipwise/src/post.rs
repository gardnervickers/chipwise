//! Lowering and posting one setup's program.

use std::{collections::BTreeMap, sync::Arc};

use chipwise_cam::{
    Part, Planned, SetupProgram,
    chain::{self, ChainError},
};
use chipwise_post::{WorkOffset, tcp};
use serde_json::{Value, json};

use crate::{
    program::{LoweredSetup, has_collision},
    setup_context::SetupContext,
};

pub fn lookup(id: &str) -> Result<Box<dyn tcp::Dialect>, String> {
    tcp::lookup(id).ok_or_else(|| format!("Unknown postprocessor {id}"))
}

pub fn tcp_options(planned: &Planned, options: Option<&Value>) -> Result<tcp::Options, String> {
    let saved = &planned.effective_post_options;
    if saved.units != "mm" {
        return Err("TCP posting requires millimetres".into());
    }
    if saved.tool_change_policy == chipwise_post::ToolChangePolicy::Preloaded {
        return Err("TCP posting requires controller-managed tool changes".into());
    }
    let mut options: tcp::Options = match options {
        Some(options) => {
            serde_json::from_value(options.clone()).map_err(|error| error.to_string())?
        }
        None => tcp::Options::default(),
    };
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

/// Post a setup, reusing the replay's lowering when its options match.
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
        part, planned, program, dialect, options, header, None, replayed, None,
    )
    .map(|(posted, _)| posted)
}

/// A setup lowered and certified for one post and its requested options.
/// Lowering certifies blends against the stock, the slowest part of posting,
/// so an export with the replay's options reuses the replay's lowering.
#[derive(Clone)]
pub struct Lowering {
    pub setup: Arc<LoweredSetup>,
    dialect: &'static str,
    requested: Value,
    certified: tcp::Options,
}

impl Lowering {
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
        part, planned, program, dialect, options, header, None, None, None,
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
fn post_lowered_setup(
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
) -> Result<(tcp::Posted, Lowering), ChainError> {
    if has_collision(planned, &program.setup) {
        return Err("Resolve the toolpath collision before posting.".into());
    }
    let mut options = for_dialect(dialect, options);
    let requested = serde_json::to_value(&options).map_err(|error| error.to_string())?;
    let lowering = match replayed
        .filter(|lowering| lowering.dialect == dialect.id() && lowering.requested == requested)
    {
        Some(lowering) => {
            if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
                eprintln!(
                    "chipwise-cam server timing: {} reuses its replay lowering",
                    program.setup
                );
            }
            lowering.clone()
        }
        None => {
            let setup = match canceled {
                Some(canceled) => LoweredSetup::build_for_post_until(
                    part,
                    planned,
                    program,
                    &mut options,
                    canceled,
                    memo,
                )?,
                None => LoweredSetup::build_for_post(part, planned, program, &mut options)?,
            };
            Lowering {
                setup: Arc::new(setup),
                dialect: dialect.id(),
                requested,
                certified: options,
            }
        }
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
    let posted = chain::post(
        &lowered.lowering,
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
    use super::header_comment;

    /// A header comment is one line that cannot end the header's comment.
    #[test]
    fn a_header_comment_is_one_safe_line() {
        assert_eq!(
            header_comment("Bracket (rev B)\nqty 4").as_deref(),
            Some("Bracket rev B qty 4")
        );
        assert_eq!(header_comment("   "), None);
        assert_eq!(header_comment(&"x".repeat(100)).map(|line| line.len()), Some(80));
    }
}
