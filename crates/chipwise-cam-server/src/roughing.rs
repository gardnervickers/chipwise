//! Read-only comparison of real native roughing plans for one published revision.
mod force_search;

use std::cmp::Ordering;
use std::sync::Mutex;

use axum::http::StatusCode;
use chipwise_cam::{Operation, Part, Planned, Planner};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::{
    ApiError,
    draft::Draft,
    geometry,
    roughing_score::{self, Score, Slotting},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OptionResult {
    id: String,
    label: String,
    patch: Option<Value>,
    eligible: bool,
    reason: Option<String>,
    score: Option<Score>,
    #[serde(skip_serializing_if = "Option::is_none")]
    slotting: Option<Slotting>,
    path_sha256: Option<String>,
    preview: Option<Value>,
    verification: Option<Verification>,
    #[serde(skip_serializing_if = "Option::is_none")]
    force_limit: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    comparison_state: Option<&'static str>,
}

impl OptionResult {
    fn check_slotting(&self) -> Result<(), String> {
        self.slotting
            .as_ref()
            .ok_or("Missing lateral engagement assessment")?
            .qualify()
    }

    fn new(id: &str, label: String, patch: Option<Value>) -> Self {
        Self {
            id: id.into(),
            label,
            patch,
            eligible: false,
            reason: None,
            score: None,
            slotting: None,
            path_sha256: None,
            preview: None,
            verification: None,
            force_limit: None,
            comparison_state: None,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TargetCheck {
    setup: String,
    target_sha256: String,
    tolerance_mm: f64,
    residual_cells: u64,
    unexplained_cells: u64,
    residual_volume_mm3: [f64; 2],
    gouge_cells: u64,
    gouge_volume_mm3: [f64; 2],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Verification {
    #[serde(skip)]
    posted_force: Option<Value>,
    setups: Vec<TargetCheck>,
    blocking_finding: Option<String>,
    stock_review_required: bool,
    // Sum of additional solid in the selected rougher's sampled final columns.
    additional_stock_mm3: Option<f64>,
    max_added_thickness_mm: Option<f64>,
    coverage_columns: usize,
}

fn operation<'a>(plan: &'a Planned, id: &str) -> Result<&'a Operation, String> {
    plan.job
        .operations
        .iter()
        .find(|op| op.id == id)
        .ok_or_else(|| format!("Could not find operation {id} in native plan"))
}

fn value(op: &Operation, client: &str, native: &str) -> Option<f64> {
    op.calculated
        .as_ref()
        .and_then(|calc| calc["effective"][native].as_f64())
        .or_else(|| op.params[native]["value"].as_f64())
        .or_else(|| op.params[client]["value"].as_f64())
        .or_else(|| op.calculated.as_ref()?.get(native)?.as_f64())
}

const FIXED: [(&str, &str); 4] = [
    ("feed", "feed_mm_min"),
    ("plunge", "plunge_mm_min"),
    ("rpm", "spindle_rpm"),
    ("stepdown", "stepdown_mm"),
];

fn effective_strategy(op: &Operation) -> Option<&str> {
    op.calculated.as_ref()?["effective_strategy"].as_str()
}

fn proposals(op: &Operation, diameter: f64) -> Result<Vec<OptionResult>, String> {
    let strategy = effective_strategy(op).ok_or("Missing effective roughing strategy")?;
    let width = value(op, "stepover", "stepover_mm").ok_or("Missing roughing stepover")?;
    let cap =
        value(op, "radialEngagementPct", "max_engagement_pct").ok_or("Missing engagement limit")?;
    let mut proposals = Vec::new();
    for alt in ["raster", "offset", "adaptive"] {
        if alt == strategy {
            continue;
        }
        let mut params = Map::new();
        params.insert("strategy".into(), json!(alt));
        if alt == "adaptive" {
            let radial_pct = cap.min(20.);
            params.insert("radialEngagementPct".into(), json!(radial_pct));
            params.insert(
                "stepover".into(),
                json!(width.min(diameter * radial_pct / 100.)),
            );
        }
        // The native calculator sizes a full-width cut differently from an
        // adaptive cut. Preserve the original chip load and axial layering.
        if strategy == "adaptive" || alt == "adaptive" {
            for (client, native) in FIXED {
                let setting =
                    value(op, client, native).ok_or_else(|| format!("Missing {client}"))?;
                params.insert(client.into(), json!(setting));
            }
        }
        let label = match alt {
            "raster" => "Raster".into(),
            "offset" => "Offset".into(),
            _ => format!("Adaptive · {}% radial limit", cap.min(20.)),
        };
        proposals.push(OptionResult::new(
            alt,
            label,
            Some(json!({"params":params})),
        ));
    }
    let (params, label) = if strategy == "adaptive" {
        let new_cap = cap / 2.;
        let new_width = (width / 2.).min(diameter * new_cap / 100.);
        (
            json!({"radialEngagementPct":new_cap, "stepover":new_width}),
            format!("Adaptive · {new_cap}% radial limit"),
        )
    } else {
        (
            json!({"stepover":width / 2.}),
            format!("{} · {:.2} mm stepover", title(strategy), width / 2.),
        )
    };
    proposals.push(OptionResult::new(
        "narrower",
        label,
        Some(json!({"params":params})),
    ));
    let depth = value(op, "stepdown", "stepdown_mm").ok_or("Missing axial depth")?;
    let mut params = Map::new();
    for (client, native) in FIXED {
        let setting = value(op, client, native).ok_or_else(|| format!("Missing {client}"))?;
        params.insert(
            client.into(),
            json!(if client == "stepdown" {
                depth / 2.
            } else {
                setting
            }),
        );
    }
    proposals.push(OptionResult::new(
        "shallower",
        format!("{} · {:.2} mm stepdown", title(strategy), depth / 2.),
        Some(json!({"params":params})),
    ));
    Ok(proposals)
}

fn title(key: &str) -> &str {
    match key {
        "raster" => "Raster",
        "adaptive" => "Adaptive",
        "offset" => "Offset",
        other => other,
    }
}

fn verification(plan: &Planned, op: &Operation) -> Result<Verification, String> {
    let simulation = chipwise_cam::simulate(plan);
    let mut finding = (simulation["export"]["eligible"] != true).then(|| {
        simulation["export"]["blocking_reasons"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .unwrap_or("Native verification did not clear the plan")
            .to_owned()
    });
    let mut setups = Vec::new();
    let mut stock_review_required = false;
    let mut posted_force = None;
    for program in &plan.programs {
        let setup = simulation["setups"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["setup"] == program.setup)
            .ok_or("Native setup stock verification missing")?;
        if program.setup == op.setup {
            posted_force = setup["postedForceLimits"].get(&op.id).cloned();
        }
        for problem in setup["problems"]
            .as_array()
            .ok_or("Native setup findings missing")?
        {
            // Native verification groups operator-reviewable leftover witnesses per
            // setup. Keep the approval state independent of the relative stock comparison.
            if problem["kind"] == "left"
                && problem["severity"] == "warning"
                && problem["blocksPost"] == true
                && problem["stockReview"].is_string()
            {
                stock_review_required |= problem["accepted"] != true;
            } else if problem["severity"] == "error" || problem["blocksPost"] == true {
                finding.get_or_insert_with(|| {
                    problem["message"]
                        .as_str()
                        .unwrap_or("Blocking stock or toolpath finding")
                        .into()
                });
            }
        }
        let check = &setup["leftover"];
        if check["status"] != "compared" {
            return Err("The native stock-to-part comparison was incomplete".into());
        }
        let unexplained_cells = check["stock_review"]["unaddressed_definite_cells"]
            .as_u64()
            .ok_or("Missing native leftover-stock assessment")?;
        let summary = |field: &str| -> Result<(u64, [f64; 2]), String> {
            let cells = check[field]["definite_cells"]
                .as_u64()
                .ok_or("Missing stock cells")?;
            let bounds = serde_json::from_value(check[field]["volume_mm3"].clone())
                .map_err(|_| "Missing native volume bounds")?;
            Ok((cells, bounds))
        };
        let (residual_cells, residual_volume_mm3) = summary("residual")?;
        let (gouge_cells, gouge_volume_mm3) = summary("gouge")?;
        if gouge_cells > 0 {
            finding = Some("Native verification found a definite gouge".into());
        }
        setups.push(TargetCheck {
            setup: program.setup.clone(),
            target_sha256: check["target_sha256"]
                .as_str()
                .ok_or("Missing stock target")?
                .into(),
            tolerance_mm: check["tolerance_mm"]
                .as_f64()
                .ok_or("Missing comparison tolerance")?,
            residual_cells,
            unexplained_cells,
            residual_volume_mm3,
            gouge_cells,
            gouge_volume_mm3,
        });
    }
    if setups.is_empty() {
        return Err("No native setup could be verified".into());
    }
    Ok(Verification {
        posted_force,
        setups,
        blocking_finding: finding,
        stock_review_required,
        additional_stock_mm3: None,
        max_added_thickness_mm: None,
        coverage_columns: 0,
    })
}

fn fingerprint(plan: &Planned, op: &Operation) -> Result<String, String> {
    let program = plan
        .programs
        .iter()
        .find(|p| p.setup == op.setup)
        .ok_or("No setup toolpath")?;
    let mut digest = Sha256::new();
    let mut count = 0;
    for motion in program.motions.iter().filter(|m| m.operation == op.id) {
        digest.update(serde_json::to_vec(motion).map_err(|e| e.to_string())?);
        count += 1;
    }
    if count == 0 {
        return Err("Operation generated no cutter motions".into());
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn measure(
    item: &mut OptionResult,
    plan: &Planned,
    op: &Operation,
    check_current: &impl Fn() -> Result<(), ApiError>,
) -> Result<(), String> {
    if op.status.as_deref() != Some("generated") {
        return Err(op.reason.clone().unwrap_or_else(|| {
            format!("Operation is {}", op.status.as_deref().unwrap_or("pending"))
        }));
    }
    item.path_sha256 = Some(fingerprint(plan, op)?);
    item.preview = Some(geometry::roughing_preview(plan, &op.id)?);
    check_current().map_err(|e| e.message)?;
    item.score = Some(roughing_score::score(
        plan,
        &op.id,
        &mut item.slotting,
        &|| check_current().map_err(|e| e.message),
    )?);
    check_current().map_err(|e| e.message)?;
    item.verification = Some(verification(plan, op)?);
    match &item.verification.as_ref().unwrap().blocking_finding {
        Some(reason) => Err(reason.clone()),
        None => Ok(()),
    }
}

fn comparable(
    base: &Operation,
    candidate: &Operation,
    proposed_stepdown: Option<f64>,
) -> Result<(), String> {
    let tool = |op: &Operation| op.calculated.as_ref().map(|c| c["tool"].clone());
    if tool(base) != tool(candidate)
        || base.setup != candidate.setup
        || serde_json::to_value(&base.targets).ok() != serde_json::to_value(&candidate.targets).ok()
    {
        return Err("Candidate changed the selected cutter, setup, or operation targets".into());
    }
    for (client, native) in FIXED {
        let (Some(a), Some(b)) = (
            value(base, client, native),
            value(candidate, client, native),
        ) else {
            return Err(format!("Missing {client} for comparison"));
        };
        let a = if client == "stepdown" {
            proposed_stepdown.unwrap_or(a)
        } else {
            a
        };
        let tolerance = if client == "rpm" {
            0.51
        } else {
            1e-6 * a.abs().max(1.)
        };
        if (a - b).abs() > tolerance {
            return Err(format!("Candidate changed the current {client}"));
        }
    }
    Ok(())
}

fn remaining_difference(base: &Score, candidate: &Score) -> Result<(f64, f64), String> {
    if base.remaining.is_empty()
        || base.remaining.len() != candidate.remaining.len()
        || base.cell_area_mm2 != candidate.cell_area_mm2
    {
        return Err("Operation stock grids do not match".into());
    }
    let mut added_volume = 0.;
    let mut max_added: f64 = 0.;
    for (old, new) in base.remaining.iter().zip(&candidate.remaining) {
        let mut added = 0.;
        for [lo, hi] in new {
            let shared = old
                .iter()
                .map(|[a, b]| (hi.min(*b) - lo.max(*a)).max(0.))
                .sum::<f64>();
            added += (hi - lo - shared).max(0.);
        }
        added_volume += added * base.cell_area_mm2;
        max_added = max_added.max(added);
    }
    Ok((added_volume, max_added))
}

fn check_coverage(
    current: &OptionResult,
    option: &mut OptionResult,
    op: &Operation,
) -> Result<(), String> {
    let before = current
        .verification
        .as_ref()
        .ok_or("Current plan has no valid stock comparison")?;
    let after = option
        .verification
        .as_mut()
        .ok_or("Candidate has no valid stock comparison")?;
    let base_score = current
        .score
        .as_ref()
        .ok_or("Current toolpath could not be scored")?;
    let score = option
        .score
        .as_ref()
        .ok_or("Candidate could not be scored")?;
    let (volume, max_depth) = remaining_difference(base_score, score)?;
    after.additional_stock_mm3 = Some(volume);
    after.max_added_thickness_mm = Some(max_depth);
    after.coverage_columns = score.remaining.len();
    let tolerance = before
        .setups
        .iter()
        .find(|s| s.setup == op.setup)
        .ok_or("Missing native resolution for operation stock")?
        .tolerance_mm;
    if max_depth > tolerance + 1e-8 {
        return Err(format!(
            "Leaves up to {max_depth:.2} mm more stock immediately after this operation"
        ));
    }
    if before.setups.len() != after.setups.len() {
        return Err("Candidate dropped a verified setup".into());
    }
    for base in &before.setups {
        let alt = after
            .setups
            .iter()
            .find(|s| s.setup == base.setup && s.target_sha256 == base.target_sha256)
            .ok_or("Native stock comparisons refer to different targets")?;
        let worsens = |a: [f64; 2], b: [f64; 2]| {
            a.into_iter()
                .zip(b)
                .any(|(a, b)| b > a + a.abs() * 1e-8 + 1e-6)
        };
        if alt.unexplained_cells > base.unexplained_cells
            || alt.residual_cells > base.residual_cells
            || worsens(base.residual_volume_mm3, alt.residual_volume_mm3)
        {
            return Err(format!(
                "Final stock comparison shows more residual material in setup {}",
                base.setup
            ));
        }
        if alt.gouge_cells > base.gouge_cells
            || worsens(base.gouge_volume_mm3, alt.gouge_volume_mm3)
        {
            return Err(format!(
                "Final stock comparison increases the gouge estimate in setup {}",
                base.setup
            ));
        }
    }
    Ok(())
}

/// Identify the selected operation in the immutable published plan before
/// reserving a worker. An invalid request must not depend on planner capacity.
pub(crate) fn selected_operation(plan: &Planned, id: &str) -> Result<usize, ApiError> {
    let (index, op) = plan
        .job
        .operations
        .iter()
        .enumerate()
        .find(|(_, op)| op.id == id)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                format!("Could not find operation {id} in native plan"),
            )
        })?;
    if op.kind != "roughing" || !op.enabled {
        return Err(ApiError::invalid(
            "Select an enabled roughing operation to compare paths",
        ));
    }
    Ok(index)
}

struct Comparison<'a> {
    part: &'a Part,
    draft: &'a Draft,
    baseline: &'a Planned,
    planner: &'a Mutex<Planner>,
    nominal_times: &'a crate::sessions::NominalTimes,
    progress: &'a crate::sessions::Reporter,
    op: &'a Operation,
    check_current: &'a dyn Fn() -> Result<(), ApiError>,
}

impl Comparison<'_> {
    fn plan(&self, patch: &Value) -> Result<Planned, String> {
        (self.check_current)().map_err(|e| e.message)?;
        let mut shadow = self.draft.clone();
        shadow.edit(
            "edit",
            Some(&self.op.id),
            patch,
            Some(self.baseline),
            self.part,
        )?;
        let input = shadow.prepare(self.part)?;
        self.planner
            .lock()
            .map_err(|e| e.to_string())?
            .plan_preview(self.part, input)
    }

    fn qualify(
        &self,
        current: &OptionResult,
        item: &mut OptionResult,
        plan: &Planned,
    ) -> Result<(), String> {
        let candidate = operation(plan, &self.op.id)?;
        (self.check_current)().map_err(|e| e.message)?;
        measure(item, plan, candidate, &self.check_current)?;
        item.check_slotting()?;
        let proposed_stepdown = item
            .patch
            .as_ref()
            .and_then(|p| p["params"]["stepdown"].as_f64());
        comparable(self.op, candidate, proposed_stepdown)?;
        for expected in self
            .baseline
            .job
            .operations
            .iter()
            .filter(|o| o.status.as_deref() == Some("generated"))
        {
            if operation(plan, &expected.id)?.status.as_deref() != Some("generated") {
                return Err(format!(
                    "Candidate prevented operation {} from generating",
                    expected.name
                ));
            }
        }
        check_coverage(current, item, self.op)
    }
}

pub(crate) fn compare(
    part: &Part,
    draft: &Draft,
    baseline: &Planned,
    planner: &Mutex<Planner>,
    nominal_times: &crate::sessions::NominalTimes,
    progress: &crate::sessions::Reporter,
    operation_index: usize,
    rev: u64,
    limit_n: Option<f64>,
    check_current: impl Fn() -> Result<(), ApiError>,
) -> Result<Value, ApiError> {
    check_current()?;
    let op = &baseline.job.operations[operation_index];
    let id = op.id.as_str();
    let mut current = OptionResult::new(
        "current",
        format!(
            "Current · {}",
            title(effective_strategy(op).unwrap_or("roughing"))
        ),
        None,
    );
    let comparison = Comparison {
        part,
        draft,
        baseline,
        planner,
        nominal_times,
        progress,
        op,
        check_current: &check_current,
    };
    let no_result = |current: OptionResult| json!({"rev":rev,"opId":id,"maxCuttingForceN":limit_n,"winner":null,"lightest":null,"options":[current]});
    // A refused installed schedule has no force-certified motions. Recover the
    // target's nominal geometry to establish the reference stock and times;
    // every selectable candidate still passes the requested cap and posted replay.
    let refused_limit = op.max_cutting_force_n.is_some()
        && op.status.as_deref() == Some("refused")
        && op
            .calculated
            .as_ref()
            .is_some_and(|calc| calc["forceLimit"]["status"] == "refused");
    let nominal = if limit_n.is_some() && refused_limit {
        current.comparison_state = Some("nominal-reference");
        current.label = format!(
            "Current geometry · {} (uncapped reference)",
            title(effective_strategy(op).unwrap_or("roughing"))
        );
        let rebuilt = comparison.plan(&json!({"maxCuttingForceN":null}));
        check_current()?;
        match rebuilt {
            Ok(plan) => Some(plan),
            Err(reason) => {
                current.reason = Some(reason);
                return Ok(no_result(current));
            }
        }
    } else {
        None
    };
    let comparison = if let Some(plan) = nominal.as_ref() {
        let Ok(op) = operation(plan, id) else {
            current.reason =
                Some("The target operation is missing from the uncapped geometry".into());
            return Ok(no_result(current));
        };
        if op.status.as_deref() != Some("generated") || op.max_cutting_force_n.is_some() {
            current.reason = Some(
                op.reason
                    .clone()
                    .unwrap_or_else(|| "The uncapped operation has no generated path".into()),
            );
            return Ok(no_result(current));
        }
        Comparison {
            baseline: plan,
            op,
            ..comparison
        }
    } else {
        comparison
    };
    match measure(
        &mut current,
        comparison.baseline,
        comparison.op,
        &check_current,
    )
    .and_then(|()| current.check_slotting())
    {
        Ok(()) => current.eligible = nominal.is_none(),
        Err(reason) => current.reason = Some(reason),
    }
    check_current()?;
    if current.score.is_none() || current.verification.is_none() {
        return Ok(no_result(current));
    }
    let diameter = current
        .slotting
        .as_ref()
        .ok_or_else(|| ApiError::invalid("Missing measured roughing cutter diameter"))?
        .cutter_diameter_mm;
    let mut options = proposals(comparison.op, diameter).map_err(ApiError::invalid)?;
    if let Some(limit) = limit_n {
        return force_search::search(&comparison, current, options, limit, rev);
    }
    for item in &mut options {
        check_current()?;
        let evaluate = |item: &mut OptionResult| -> Result<(), String> {
            let plan = comparison.plan(item.patch.as_ref().expect("candidate patch"))?;
            let qualified = comparison.qualify(&current, item, &plan);
            // Opening Guided Roughing already measured these unthrottled paths.
            // Preserve their geometry times for the first force-limit search.
            if op.max_cutting_force_n.is_none()
                && let Some(score) = &item.score
            {
                nominal_times.record(
                    id,
                    item.patch.as_ref().expect("candidate patch"),
                    score.seconds,
                );
            }
            qualified
        };
        match evaluate(item) {
            Ok(()) => item.eligible = true,
            Err(reason) => item.reason = Some(reason),
        }
    }
    options.insert(0, current);
    let eligible = || {
        options
            .iter()
            .filter(|o| o.eligible)
            .filter_map(|o| Some((o, o.score.as_ref()?)))
    };
    let best = eligible()
        .map(|(_, s)| s.peak_chip_area_mm2)
        .min_by(f64::total_cmp);
    let lightest = best.and_then(|minimum| {
        eligible()
            .filter(|(_, s)| s.peak_chip_area_mm2 <= minimum * 1.01 + 1e-12)
            .min_by(|(a, x), (b, y)| {
                x.seconds
                    .total_cmp(&y.seconds)
                    .then_with(|| match (a.id.as_str(), b.id.as_str()) {
                        ("current", "current") => Ordering::Equal,
                        ("current", _) => Ordering::Less,
                        (_, "current") => Ordering::Greater,
                        _ => a.id.cmp(&b.id),
                    })
            })
            .map(|(o, _)| o.id.as_str())
    });
    let current_peak = options[0]
        .score
        .as_ref()
        .expect("validated current score")
        .peak_chip_area_mm2;
    let slotted_reference = options[0]
        .slotting
        .as_ref()
        .is_some_and(|stats| stats.sustained);
    let winner = fastest_qualified(
        eligible().map(|(o, s)| (o.id.as_str(), s.seconds, s.peak_chip_area_mm2)),
        current_peak,
        slotted_reference,
    );
    Ok(json!({"rev":rev,"opId":id,"winner":winner,"lightest":lightest,"options":options}))
}

/// Keep the reference's chip-area ceiling when its lateral cut qualifies. If
/// the reference slots, a clean candidate can legitimately have a higher peak
/// chip area while still satisfying the operation's machine and stock checks.
fn fastest_qualified<'a>(
    choices: impl IntoIterator<Item = (&'a str, f64, f64)>,
    current_peak: f64,
    slotted_reference: bool,
) -> Option<&'a str> {
    choices
        .into_iter()
        .filter(|(_, _, area)| slotted_reference || *area <= current_peak * (1. + 1e-9))
        .min_by(|(a, ta, aa), (b, tb, ab)| {
            ta.total_cmp(tb)
                .then_with(|| aa.total_cmp(ab))
                .then_with(|| (*a != "current").cmp(&(*b != "current")))
                .then_with(|| a.cmp(b))
        })
        .map(|(id, _, _)| id)
}

#[cfg(test)]
mod slot_selection_tests {
    use super::fastest_qualified;

    #[test]
    fn a_slotted_reference_can_be_replaced_by_a_faster_qualified_side_cut_above_its_peak() {
        // Both clean side-cut alternatives have a larger peak chip area than
        // the existing full slot. The existing slot has already failed qualification.
        let sides = [("raster", 240., 0.12), ("offset", 210., 0.15)];
        assert_eq!(fastest_qualified(sides, 0.10, true), Some("offset"));
        assert_eq!(fastest_qualified(sides, 0.10, false), None);
        assert_eq!(fastest_qualified(sides, 0.13, false), Some("raster"));
    }

    #[test]
    fn adaptive_proposals_respect_both_saved_width_and_requested_radial_limit() {
        use super::{Operation, proposals};
        use serde_json::json;
        let settings = |strategy, width| Operation {
            calculated: Some(json!({"effective_strategy":strategy,"effective":{
                "stepover_mm":width, "max_engagement_pct":20., "feed_mm_min":900.,
                "plunge_mm_min":200., "spindle_rpm":5000., "stepdown_mm":2.
            }})),
            ..Operation::default()
        };
        for (strategy, width, proposal, expected_width, expected_cap) in [
            ("raster", 6., "adaptive", 2.4, 20.),
            ("offset", 1., "adaptive", 1., 20.),
            ("adaptive", 6., "narrower", 1.2, 10.),
            ("adaptive", 1., "narrower", 0.5, 10.),
        ] {
            let candidates = proposals(&settings(strategy, width), 12.).unwrap();
            let patch = candidates
                .iter()
                .find(|o| o.id == proposal)
                .unwrap()
                .patch
                .as_ref()
                .unwrap();
            assert_eq!(patch["params"]["stepover"].as_f64(), Some(expected_width));
            assert_eq!(
                patch["params"]["radialEngagementPct"].as_f64(),
                Some(expected_cap)
            );
        }
    }
}
