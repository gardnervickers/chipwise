//! Match posted operation comments to work-frame authorization and replay setups in order.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use chipwise_gcode::linuxcnc::source_lines;
use chipwise_geom::removal::RemovalVolumes;
use chipwise_kinematics::Transform;
use chipwise_sim::{
    motion::OperationLines,
    stock::{FlipCleanupScope, StockTransfer, Summary},
    tool::Tool,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::simulation::{Input, ReplayOptions, read_profile, read_program, read_stock, replay};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Operation {
    pub op_id: String,
    pub post_number: usize,
    pub label: String,
    pub authorized_removal: RemovalVolumes,
}

pub(crate) fn match_operations(
    comments: &[(usize, &str, OperationLines)],
    operations: &[Operation],
) -> Result<(), String> {
    if operations.is_empty() || comments.len() != operations.len() {
        return Err(format!(
            "Expected {} posted operation comments, found {}",
            operations.len(),
            comments.len()
        ));
    }
    let mut last = 0;
    for ((number, label, lines), operation) in comments.iter().zip(operations) {
        if *number <= last || *number != operation.post_number || *label != operation.label {
            return Err(format!(
                "Line {}: expected OP {} {:?} for {}, found OP {number} {label:?}",
                lines.first, operation.post_number, operation.label, operation.op_id,
            ));
        }
        last = *number;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Alignment {
    finish_tolerance_mm: f64,
    mesh_deflection_mm: f64,
    setups: Vec<SetupEntry>,
    face_ids: Option<Vec<usize>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SetupEntry {
    Skipped {
        id: String,
        index: usize,
        skipped: bool,
        reason: String,
    },
    Active(Box<Setup>),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Setup {
    id: String,
    index: usize,
    work_offset: String,
    stock_min: [f64; 3],
    stock_max: [f64; 3],
    stock_size: [f64; 3],
    stl: PathBuf,
    operations: Vec<Operation>,
    tools: Vec<Tool>,
    to_previous: Option<Transform>,
    flip_cleanup: Option<FlipCleanupScope>,
}

impl Setup {
    fn matches_header(&self, source: &str) -> bool {
        let [x, y, z] = self.stock_size;
        let expected = [
            format!("Work offset = {}", self.work_offset),
            format!("Stock = {x:.2} x {y:.2} x {z:.2} mm"),
        ];
        let mut counts = [0; 2];
        for line in source_lines(source.trim_start_matches('\u{feff}')).map(str::trim) {
            if line.is_empty() || line == "%" {
                continue;
            }
            let Some(comment) = line.strip_prefix('(').and_then(|s| s.strip_suffix(')')) else {
                break;
            };
            let comment = comment.strip_prefix("PROGRAM ").unwrap_or(comment);
            for (i, field) in ["Work offset = ", "Stock = "].iter().enumerate() {
                if comment.starts_with(field) {
                    if comment != expected[i] {
                        return false;
                    }
                    counts[i] += 1;
                }
            }
        }
        counts == [1, 1]
    }

    fn input(&self) -> Input {
        Input::stock_box(self.stock_min, self.stock_max)
    }
}

impl Alignment {
    fn read(path: &Path) -> Result<Self, String> {
        let parse = || {
            let alignment: Self = serde_json::from_slice(&fs::read(path)?)?;
            Ok::<_, Box<dyn std::error::Error>>(alignment)
        };
        let alignment = parse().map_err(|error| format!("{}: {error}", path.display()))?;
        let mut ids = BTreeSet::new();
        let mut have_previous = false;
        for (position, entry) in alignment.setups.iter().enumerate() {
            let (id, index) = match entry {
                SetupEntry::Skipped {
                    id,
                    index,
                    skipped,
                    reason,
                } => {
                    if !skipped || reason.is_empty() {
                        return Err(format!("Invalid skipped setup {id}"));
                    }
                    (id, *index)
                }
                SetupEntry::Active(setup) => {
                    if have_previous != setup.to_previous.is_some() {
                        return Err(format!(
                            "Unexpected or missing stock transform for setup {}",
                            setup.id
                        ));
                    }
                    if setup.flip_cleanup.is_some() && alignment.face_ids.is_none() {
                        return Err(format!(
                            "Missing STEP face IDs for flip cleanup in setup {}",
                            setup.id
                        ));
                    }
                    have_previous = true;
                    (&setup.id, setup.index)
                }
            };
            if !ids.insert(id) || index != position {
                return Err(format!(
                    "Duplicate or out-of-order alignment setup {id} at index {index}"
                ));
            }
        }
        Ok(alignment)
    }

    fn active(&self) -> impl Iterator<Item = &Setup> {
        self.setups.iter().filter_map(|entry| match entry {
            SetupEntry::Active(setup) => Some(setup.as_ref()),
            SetupEntry::Skipped { .. } => None,
        })
    }

    fn match_setup(&self, source: &str) -> Result<&Setup, String> {
        let mut matches = self.active().filter(|setup| setup.matches_header(source));
        let setup = matches
            .next()
            .ok_or("No alignment setup matches the program header")?;
        if matches.next().is_some() {
            return Err("Multiple alignment setups match the program header".into());
        }
        Ok(setup)
    }

    fn options<'a>(&self, setup: &'a Setup) -> ReplayOptions<'a> {
        ReplayOptions {
            operations: Some(&setup.operations),
            setup_tools: Some(&setup.tools),
            mesh_deflection: self.mesh_deflection_mm,
            finish_tolerance: self.finish_tolerance_mm,
            ..ReplayOptions::default()
        }
    }
}

pub fn simulate_aligned_program(
    program: &Path,
    machine: &Path,
    alignment_path: &Path,
    setup_id: &str,
    stock: Option<&Path>,
    part: Option<&Path>,
) -> Result<(Value, bool), String> {
    let alignment = Alignment::read(alignment_path)?;
    let source = read_program(program)?;
    let setup = alignment.match_setup(&source)?;
    if setup.id != setup_id {
        return Err(format!(
            "Program matches setup {}, expected {setup_id}",
            setup.id
        ));
    }
    let input = stock
        .map(read_stock)
        .transpose()?
        .unwrap_or_else(|| setup.input());
    let aligned_part = alignment_path.with_file_name(&setup.stl);
    let (report, errors, _) = replay(
        &source,
        &read_profile(machine)?,
        input,
        Some(part.unwrap_or(&aligned_part)),
        alignment.options(setup),
    )?;
    Ok((report, errors))
}

/// Replay the programs in manifest order. Intermediate leftover is diagnostic.
pub fn simulate_chain(
    alignment_path: &Path,
    machine: &Path,
    programs: &[PathBuf],
    stock: Option<&Path>,
) -> Result<(Value, bool), String> {
    let alignment = Alignment::read(alignment_path)?;
    let setups: Vec<_> = alignment.active().collect();
    if setups.is_empty() || programs.len() != setups.len() {
        return Err(format!(
            "Chain requires one program per active setup (expected {}, found {})",
            setups.len(),
            programs.len(),
        ));
    }
    let profile = read_profile(machine)?;
    let stock_input = stock.map(read_stock).transpose()?;
    let mut previous = None;
    let mut reports = Vec::new();
    let mut errors = false;
    let mut total = Summary::default();
    let mut leftover_in_scope = None;
    let count = setups.len();
    for (position, (program, setup)) in programs.iter().zip(setups).enumerate() {
        let source = read_program(program)?;
        let matched = alignment
            .match_setup(&source)
            .map_err(|error| format!("{}: {error}", program.display()))?;
        if matched.index != setup.index {
            return Err(format!(
                "{} matches setup {}, expected {}",
                program.display(),
                matched.id,
                setup.id
            ));
        }
        let transfer = if let Some(transform) = setup.to_previous {
            Some(
                previous
                    .as_ref()
                    .and_then(|stock| StockTransfer::new(stock, transform))
                    .ok_or_else(|| {
                        format!(
                            "Cannot transfer stock into setup {}: unsupported remount",
                            setup.id
                        )
                    })?,
            )
        } else {
            None
        };
        let fit = transfer.as_ref().map(|transfer| stock_fit(setup, transfer));
        let input = match &stock_input {
            Some(input) if position == 0 => input.clone(),
            Some(input) => input.for_setup(setup.stock_min, setup.stock_max),
            None => setup.input(),
        };
        let part = alignment_path.with_file_name(&setup.stl);
        let (mut report, mut failed, stock) = replay(
            &source,
            &profile,
            input,
            Some(&part),
            ReplayOptions {
                transfer,
                timeline: false,
                face_ids: alignment.face_ids.as_deref(),
                ..alignment.options(setup)
            },
        )
        .map_err(|error| format!("Setup {} ({}): {error}", setup.id, program.display()))?;
        if position + 1 == count
            && let Some(scope) = &setup.flip_cleanup
        {
            let cleanup = stock.leftover_review_where(
                |point, hit| scope.contains(point, hit.face),
                |_, _| false,
                &AtomicBool::new(false),
            )?;
            leftover_in_scope = Some(cleanup.max_mm);
            failed |= !cleanup.regions.is_empty();
            report["flipCleanup"] = json!({
                "status": if cleanup.regions.is_empty() { "PASS" } else { "FAIL" },
                "regions": cleanup.regions,
            });
        }
        let summary = stock.summary;
        total.leftover_max_mm = summary.leftover_max_mm;
        total.gouge_max_mm = total.gouge_max_mm.max(summary.gouge_max_mm);
        total.authorized_gouge_max_mm = total
            .authorized_gouge_max_mm
            .max(summary.authorized_gouge_max_mm);
        total.collisions += summary.collisions;
        errors |= failed;
        let fields = report["summary"]
            .as_object_mut()
            .expect("simulation summary");
        fields.remove("leftoverInScopeMaxMm");
        fields.insert(
            "perSetupLeftoverMaxMm".into(),
            json!(summary.leftover_max_mm),
        );
        fields.remove("leftoverMaxMm");
        report["setupId"] = json!(setup.id);
        report["program"] = json!(program);
        report["stockFit"] = json!(fit);
        report["status"] = json!(if failed { "FAIL" } else { "PASS" });
        reports.push(report);
        previous = Some(stock);
    }
    let mut report = json!({
        "summary": {
            "finalLeftoverMaxMm": total.leftover_max_mm,
            "gougeMaxMm": total.gouge_max_mm,
            "authorizedGougeMaxMm": total.authorized_gouge_max_mm,
            "collisions": total.collisions,
        },
        "perSetup": reports,
    });
    if let Some(max_mm) = leftover_in_scope {
        report["summary"]["finalLeftoverInScopeMaxMm"] = json!(max_mm);
    }
    Ok((report, errors))
}

fn stock_fit(setup: &Setup, transfer: &StockTransfer<'_>) -> Value {
    let bounds = transfer.material_bounds();
    let status = match bounds {
        None => "empty",
        Some((min, max))
            if (0..3).any(|axis| {
                min[axis] < setup.stock_min[axis] - 1e-6 || max[axis] > setup.stock_max[axis] + 1e-6
            }) =>
        {
            "outsideExpectedBounds"
        }
        Some(_) => "fits",
    };
    json!({
        "status": status,
        "expected": {"min": setup.stock_min, "max": setup.stock_max},
        "carried": bounds.map(|(min, max)| json!({"min": min, "max": max})),
    })
}

#[cfg(test)]
mod tests {
    use chipwise_sim::motion::numbered_comment_operations;

    use super::{Operation, match_operations};

    #[test]
    fn operation_mapping_requires_the_exact_numbered_comment_sequence() {
        let operations = [1, 2].map(|post_number| Operation {
            op_id: format!("spot-{post_number}"),
            post_number,
            label: "Spot drill 2 holes".into(),
            authorized_removal: Default::default(),
        });
        let first = "(OP 1: Spot drill 2 holes)\nG1 X1\n";
        let second = "(OP 2: Spot drill 2 holes)\nG1 X2\n";
        assert!(
            match_operations(
                &numbered_comment_operations(&format!("{first}{second}")),
                &operations,
            )
            .is_ok()
        );
        for source in [
            first.to_owned(),
            format!("{first}{first}"),
            format!("{second}{first}"),
            format!("{first}(OP 2: Spot drill 3 holes)\nG1 X2\n"),
        ] {
            assert!(match_operations(&numbered_comment_operations(&source), &operations).is_err());
        }
    }
}
