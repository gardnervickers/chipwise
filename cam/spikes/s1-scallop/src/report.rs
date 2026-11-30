use super::*;
mod compact;
mod compact_svg;
mod final_tables;
pub(super) use compact::compact as compact_results;
use std::{collections::BTreeMap, fmt::Write, path::Path};

fn put_json(path: &Path, value: &Value) -> Result<(), String> {
    let mut out = String::new();
    if let Some(map) = value.as_object() {
        out.push_str("{\n");
        for (index, (key, value)) in map.iter().enumerate() {
            if index != 0 {
                out.push_str(",\n");
            }
            let key = serde_json::to_string(key).map_err(|e| e.to_string())?;
            let value = serde_json::to_string(value).map_err(|e| e.to_string())?;
            write!(out, "  {key}: {value}").unwrap();
        }
        out.push_str("\n}\n");
    } else {
        out = serde_json::to_string(value).map_err(|e| e.to_string())?;
        out.push('\n');
    }
    fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))
}

fn abs_stats(mut values: Vec<f64>, spacing: f64) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    values.sort_by(f64::total_cmp);
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let p95 = values[((values.len() - 1) as f64 * 0.95).ceil() as usize];
    let max = values[values.len() - 1];
    json!({
        "samples":values.len(), "mean_mm":mean, "p95_mm":p95, "max_mm":max,
        "mean_spacing":mean/spacing, "p95_spacing":p95/spacing, "max_spacing":max/spacing
    })
}

fn distance(case: &Case, field: &[f64], spacing: f64) -> Value {
    let errors = case
        .mesh
        .vertices()
        .iter()
        .zip(field)
        .filter_map(|(&p, &d)| case.truth(p).map(|truth| (d - truth).abs()))
        .collect();
    abs_stats(errors, spacing)
}

fn field_json(field: &Field) -> Value {
    let (min, max) = field
        .values
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), &v| {
            (min.min(v), max.max(v))
        });
    json!({"vertices":field.values.len(), "min":min, "max":max, "solver":field.diagnostics})
}

struct Row {
    name: String,
    data: Value,
    field: Option<Vec<f64>>,
}

pub(super) fn run(
    config: Config,
    name: &str,
    output: &Path,
    trials: usize,
    figure: bool,
) -> Result<(), String> {
    run_row(config, name, output, trials, figure, false).map(|_| ())
}

fn run_row(
    config: Config,
    name: &str,
    output: &Path,
    trials: usize,
    figure: bool,
    keep_field: bool,
) -> Result<Row, String> {
    let directory = output.join(config.id.name());
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    eprintln!("{} / {name}", config.id.name());
    let mut data = json!({
        "case":config.id.name(), "solver":config.solver.name(), "settings":config.to_json(),
        "requested_cusp_mm":config.id.cusp(), "nominal_spacing_mm":nominal_spacing(config.id)
    });
    let mut field = None;
    let t = Instant::now();
    match prepare(config) {
        Err(error) => {
            data["error"] = json!({"stage":"mesh preparation","message":error});
            fs::write(
                directory.join(format!("{name}.svg")),
                failure_svg(config.id.name(), name, &error),
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(case) => {
            let prep_ms = elapsed(t);
            data["mesh"] = case.prep.clone();
            let mut plan = plan(config, &case);
            let spacing = plan
                .spacing
                .as_ref()
                .map_or(nominal_spacing(config.id), |s| s.uniform_mm);
            data["uniform_spacing_mm"] = json!(spacing);
            if let Some((stage, error)) = &plan.error {
                data["error"] = json!({"stage":stage,"message":error});
            }
            if let Some(unweighted) = &plan.unweighted {
                data["unweighted"] = field_json(unweighted);
                data["distance_error"] = distance(&case, &unweighted.values, spacing);
                data["unweighted_local"] = local_metrics::measure(
                    &case,
                    &unweighted.values,
                    None,
                    spacing,
                    plan.uniform_levels.as_ref(),
                );
                if keep_field {
                    field = Some(unweighted.values.clone());
                }
            }
            if let Some(weighted) = &plan.weighted {
                data["weighted"] = field_json(weighted);
                data["weighted_local"] = local_metrics::measure(
                    &case,
                    &weighted.values,
                    plan.spacing.as_ref().map(|s| s.scale.as_slice()),
                    spacing,
                    plan.weighted_levels.as_ref(),
                );
            }
            if let Some(metric) = &plan.spacing {
                data["spacing_metric"] = metric.diagnostics.clone();
            }
            if let Some(sets) = &plan.uniform_levels {
                data["uniform_levels"] = json!(sets.metrics);
            }
            if let Some(sets) = &plan.weighted_levels {
                data["weighted_levels"] = json!(sets.metrics);
            }
            let validation_start = Instant::now();
            let mut heatmap = None;
            let mut coverage = None;
            if !config.distance_only && !is_failure(config.id) {
                if config.solver == Solver::Parallel {
                    match eval::parallel(&case, spacing) {
                        Ok(evaluation) => {
                            data["uniform_cusp"] = evaluation.metrics;
                            heatmap = Some(evaluation.heatmap);
                            coverage = Some(evaluation.coverage);
                        }
                        Err(error) => {
                            data["error"] = json!({"stage":"parallel replay","message":error})
                        }
                    }
                } else {
                    for (key, sets) in [
                        ("uniform_cusp", plan.uniform_levels.as_ref()),
                        ("weighted_cusp", plan.weighted_levels.as_ref()),
                    ] {
                        if let Some(sets) = sets {
                            match eval::evaluate(&case, &sets.curves, spacing) {
                                Ok(evaluation) => {
                                    data[key] = evaluation.metrics;
                                    if figure {
                                        heatmap = Some(evaluation.heatmap);
                                        coverage = Some(evaluation.coverage);
                                    }
                                }
                                Err(error) => data[key] = json!({"error":error}),
                            }
                        }
                    }
                }
            }
            let evaluation_ms = elapsed(validation_start);
            if figure || data.get("error").is_some() {
                let error = data["error"]["message"].as_str().unwrap_or("");
                let curves = plan
                    .weighted_levels
                    .as_ref()
                    .or(plan.uniform_levels.as_ref());
                fs::write(
                    directory.join(format!("{name}.svg")),
                    svg(
                        &case,
                        name,
                        curves.map(|l| l.curves.as_slice()),
                        plan.unweighted.as_ref().map(|f| f.values.as_slice()),
                        heatmap.as_deref(),
                        coverage.as_deref(),
                        config.id.cusp(),
                        error,
                    ),
                )
                .map_err(|e| e.to_string())?;
            }
            let analysis = trial(&plan, prep_ms);
            drop(plan.unweighted.take());
            drop(plan.weighted.take());
            // Fresh worker RSS excludes this process's oracle and SVG allocations.
            let mut timing = benchmark(config, trials)?;
            if timing.is_null() {
                timing = json!({"analysis_trial": analysis});
            }
            timing["verification_replay_ms"] = json!(evaluation_ms);
            data["timing"] = timing;
        }
    }
    data["status"] = json!(if data.get("error").is_some() {
        "error"
    } else {
        "ok"
    });
    put_json(&directory.join(format!("{name}.json")), &data)?;
    Ok(Row {
        name: name.into(),
        data,
        field,
    })
}

fn retime_row(config: Config, name: &str, output: &Path, trials: usize) -> Result<Row, String> {
    let path = output.join(config.id.name()).join(format!("{name}.json"));
    let receipt = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut data: Value = serde_json::from_str(&receipt).map_err(|e| e.to_string())?;
    // Parse both settings through the same decimal conversion before comparing.
    let settings = serde_json::to_string(&config.to_json()).map_err(|e| e.to_string())?;
    let expected: Value = serde_json::from_str(&settings).map_err(|e| e.to_string())?;
    if data["settings"] != expected {
        return Err(format!(
            "{} has different benchmark settings",
            path.display()
        ));
    }
    if config.solver != Solver::Parallel {
        eprintln!("{} / {name}", config.id.name());
        let mut timing = benchmark(config, trials)?;
        if let Some(replay) = data["timing"].get("verification_replay_ms") {
            timing["verification_replay_ms"] = replay.clone();
        }
        // Preserve the original decimal spellings of all measured non-timing data.
        let prefix = "\n  \"timing\": ";
        let start = receipt.find(prefix).ok_or("receipt has no timing member")? + prefix.len();
        let mut original =
            serde_json::Deserializer::from_str(&receipt[start..]).into_iter::<Value>();
        original
            .next()
            .ok_or("empty timing member")?
            .map_err(|e| e.to_string())?;
        let end = start + original.byte_offset();
        let replacement = serde_json::to_string(&timing).map_err(|e| e.to_string())?;
        let updated = format!("{}{}{}", &receipt[..start], replacement, &receipt[end..]);
        fs::write(&path, updated).map_err(|e| format!("{}: {e}", path.display()))?;
        data["timing"] = timing;
    }
    Ok(Row {
        name: name.into(),
        data,
        field: None,
    })
}

pub(super) fn all(output: &Path, trials: usize, retime: bool) -> Result<(), String> {
    let run_row = |config, name: &str, output: &Path, trials, figure, keep_field| {
        if retime {
            retime_row(config, name, output, trials)
        } else {
            run_row(config, name, output, trials, figure, keep_field)
        }
    };
    let mut rows = BTreeMap::<String, Vec<Row>>::new();
    for id in CASES.into_iter().chain(FAILURES) {
        let group = rows.entry(id.name().into()).or_default();
        for solver in Solver::PRIMARY {
            let mut config = primary_config(id, solver);
            if matches!(id, CaseId::Fin) && solver == Solver::F {
                config.grid = Some(0.20);
                config.band = Some(0.70);
            }
            group.push(run_row(
                config,
                solver.name(),
                output,
                trials,
                true,
                matches!(id, CaseId::Mold),
            )?);
        }
        if !is_failure(id) {
            let mut config = primary_config(id, Solver::F);
            config.second_order = true;
            group.push(run_row(
                config,
                "f2",
                output,
                trials,
                true,
                matches!(id, CaseId::Mold),
            )?);
        }
        if matches!(id, CaseId::Sphere | CaseId::Ramp | CaseId::Mold) {
            group.push(run_row(
                Config::new(id, Solver::Parallel),
                "parallel",
                output,
                trials,
                true,
                false,
            )?);
        }

        if matches!(id, CaseId::RampTilted) {
            for (solver, suffix, second) in solver_rows() {
                let mut config = Config::new(id, solver);
                config.second_order = second;
                config.swept_metric = true;
                group.push(run_row(
                    config,
                    &format!("{suffix}-envelope"),
                    output,
                    trials,
                    true,
                    false,
                )?);
            }
        }
        if matches!(id, CaseId::Mold) {
            for solver in [Solver::H0, Solver::H2] {
                let mut config = Config::new(id, solver);
                config.constrained_poisson = true;
                group.push(run_row(
                    config,
                    &format!("{}-source-zero", solver.name()),
                    output,
                    trials,
                    true,
                    true,
                )?);
            }
            let mut half_edge = Config::new(id, Solver::H1);
            half_edge.prepared_step = Some(nominal_spacing(id) / 2.);
            half_edge.distance_only = true;
            group.push(run_row(
                half_edge,
                "h1-half-edge",
                output,
                trials,
                true,
                true,
            )?);
            let mut config = Config::new(id, Solver::Ref);
            config.distance_only = true;
            group.push(run_row(config, "refined", output, trials, true, true)?);
            config.solver = Solver::RefMesh;
            group.push(run_row(config, "refined-mesh", output, trials, true, true)?);
            if !retime {
                compare_fields(output, "field-comparisons", group)?;
            }
            for (label, refine, true_only, bridge) in [
                ("work", true, false, false),
                ("true", false, true, false),
                ("work-true", true, true, false),
                ("bridged", false, true, true),
                ("work-bridged", true, true, true),
            ] {
                let first = group.len();
                for (solver, suffix, second) in solver_rows() {
                    let mut config = Config::new(id, solver);
                    config.second_order = second;
                    config.working.max_edge_mm = refine.then(|| working_target(id));
                    config.working.true_boundary_only = true_only;
                    config.working.bridge_seams = bridge;
                    group.push(run_row(
                        config,
                        &format!("{label}-{suffix}"),
                        output,
                        trials,
                        true,
                        label == "work",
                    )?);
                }
                if matches!(label, "work" | "work-bridged") {
                    for solver in [Solver::Ref, Solver::RefMesh] {
                        let mut config = Config::new(id, solver);
                        config.distance_only = true;
                        config.diagnostic_levels = true;
                        config.working.max_edge_mm = Some(working_target(id));
                        config.working.true_boundary_only = true_only;
                        config.working.bridge_seams = bridge;
                        group.push(run_row(
                            config,
                            &format!("{label}-{}", solver.name()),
                            output,
                            trials,
                            false,
                            label == "work",
                        )?);
                    }
                }
                if label == "work" && !retime {
                    compare_fields(output, "work-field-comparisons", &group[first..])?;
                }
            }
        }
    }
    let mut sweeps = BTreeMap::<String, Vec<Row>>::new();
    // All analytic cases expose tessellation/seam sensitivity at a fixed input resolution.
    for id in [
        CaseId::Sphere,
        CaseId::SphereApex,
        CaseId::Ramp,
        CaseId::RampTilted,
        CaseId::Lobe,
    ] {
        let dst = sweeps.entry(id.name().into()).or_default();
        for solver in Solver::PRIMARY {
            let mut config = Config::new(id, solver);
            config.distance_only = true;
            for (tess, label) in [(Tessellation::Good, "good"), (Tessellation::Cad, "cad")] {
                config.tess = tess;
                if matches!(tess, Tessellation::Good) {
                    dst.push(run_row(
                        config,
                        &format!("{}-good", solver.name()),
                        output,
                        trials,
                        false,
                        false,
                    )?);
                }
                config.opened = true;
                config.weld = 0.;
                dst.push(run_row(
                    config,
                    &format!("{}-{label}-unwelded", solver.name()),
                    output,
                    trials,
                    false,
                    false,
                )?);
                config.weld = 0.005;
                dst.push(run_row(
                    config,
                    &format!("{}-{label}-welded", solver.name()),
                    output,
                    trials,
                    false,
                    false,
                )?);
                config.opened = false;
            }
            if matches!(id, CaseId::Sphere | CaseId::Ramp) {
                config.refinement = 2;
                if id == CaseId::Ramp {
                    config.tess = Tessellation::Good;
                    dst.push(run_row(
                        config,
                        &format!("{}-good-2x", solver.name()),
                        output,
                        trials,
                        false,
                        false,
                    )?);
                }
                config.tess = Tessellation::Cad;
                dst.push(run_row(
                    config,
                    &format!("{}-cad-2x", solver.name()),
                    output,
                    trials,
                    false,
                    false,
                )?);
            }
        }
    }
    for id in [CaseId::Sphere, CaseId::Ramp, CaseId::Lobe] {
        for opened in [false, true] {
            for refined in [false, true] {
                for (solver, suffix, second) in solver_rows() {
                    let mut config = Config::new(id, solver);
                    config.tess = Tessellation::Strip;
                    config.opened = opened;
                    config.weld = 0.;
                    config.second_order = second;
                    config.working.max_edge_mm = refined.then(|| working_target(id));
                    // Closed-strip controls include both cutter replays. The
                    // opened strip matrix isolates propagation and topology.
                    config.distance_only = opened;
                    config.diagnostic_levels = opened;
                    let label = format!(
                        "strip-{}-{}-{suffix}",
                        if opened { "open" } else { "closed" },
                        if refined { "work" } else { "raw" }
                    );
                    let group = if opened {
                        sweeps.entry(id.name().into()).or_default()
                    } else {
                        rows.entry(id.name().into()).or_default()
                    };
                    group.push(run_row(
                        config,
                        &label,
                        output,
                        trials,
                        !opened && refined,
                        false,
                    )?);
                }
            }
        }
    }

    for id in [
        CaseId::Sphere,
        CaseId::SphereApex,
        CaseId::RampPoint,
        CaseId::LobePoint,
    ] {
        let dst = sweeps.entry(id.name().into()).or_default();
        for resolution in [1, 2, 4] {
            for (solver, suffix, second) in solver_rows() {
                let mut config = Config::new(id, solver);
                config.tess = Tessellation::Good;
                config.refinement = resolution;
                config.second_order = second;
                config.distance_only = true;
                config.diagnostic_levels = true;
                let name = format!("{suffix}-resolution-{resolution}x");
                dst.push(run_row(config, &name, output, trials, false, false)?);
            }
        }
    }
    for id in [CaseId::RampPoint, CaseId::LobePoint] {
        let dst = sweeps.entry(id.name().into()).or_default();
        for resolution in [1, 2, 4] {
            for solver in [Solver::H0, Solver::H2, Solver::Mesh] {
                // Mesh marching has no time parameter; one control serves all m.
                let multipliers: &[usize] = if solver == Solver::Mesh {
                    &[1]
                } else {
                    &[1, 4, 16]
                };
                for &m in multipliers {
                    let mut config = Config::new(id, solver);
                    config.tess = Tessellation::Unstructured;
                    config.refinement = resolution;
                    config.heat.m = m as f64;
                    config.distance_only = true;
                    config.diagnostic_levels = true;
                    let prefix = format!("{}-unstructured-{resolution}x", solver.name());
                    let name = if solver == Solver::Mesh {
                        prefix
                    } else {
                        format!("{prefix}-m{m}")
                    };
                    dst.push(run_row(config, &name, output, trials, false, false)?);
                }
            }
        }
    }
    for refinement in [1, 2, 4] {
        let mut config = Config::new(CaseId::Sphere, Solver::H1);
        config.tess = Tessellation::Good;
        config.refinement = refinement;
        config.local_heat_time = true;
        config.distance_only = true;
        config.diagnostic_levels = true;
        sweeps
            .entry(config.id.name().into())
            .or_default()
            .push(run_row(
                config,
                &format!("h1-local-resolution-{refinement}x"),
                output,
                trials,
                false,
                false,
            )?);
    }
    for (config, name) in calibration_configs() {
        let dst = sweeps.entry(config.id.name().into()).or_default();
        dst.push(run_row(config, &name, output, trials, false, false)?);
    }
    for id in CASES {
        let dst = sweeps.entry(id.name().into()).or_default();
        for solver in [Solver::H0, Solver::H1, Solver::H2] {
            let mut config = primary_config(id, solver);
            config.distance_only = true;
            config.heat.m = 1.;
            config.local_heat_time = true;
            dst.push(run_row(
                config,
                &format!("{}-m1", solver.name()),
                output,
                trials,
                false,
                false,
            )?);
        }
        if matches!(
            id,
            CaseId::Sphere | CaseId::SphereApex | CaseId::Ramp | CaseId::Mold
        ) {
            for solver in [Solver::H0, Solver::H2] {
                for bc in [Boundary::Dirichlet, Boundary::Average] {
                    let mut config = Config::new(id, solver);
                    config.distance_only = true;
                    config.heat.boundary = bc;
                    dst.push(run_row(
                        config,
                        &format!("{}-{}", solver.name(), bc_name(bc)),
                        output,
                        trials,
                        false,
                        false,
                    )?);
                }
            }
        }
    }
    let mut isolate = Config::new(CaseId::Sphere, Solver::H1);
    isolate.tess = Tessellation::Good;
    isolate.isolate_remesh = true;
    isolate.distance_only = true;
    sweeps
        .entry(isolate.id.name().into())
        .or_default()
        .push(run_row(
            isolate,
            "h1-good-isolation",
            output,
            trials,
            false,
            false,
        )?);
    for id in [CaseId::Sphere, CaseId::Ramp, CaseId::Mold, CaseId::Fin] {
        let dst = sweeps.entry(id.name().into()).or_default();
        let nominal = nominal_spacing(id);
        for (h, w, order, label) in [
            (1., 1.5, false, "coarse"),
            (0.25, 1.5, false, "fine"),
            (0.5, 0.9, false, "thin-band"),
            (0.5, 2.5, false, "wide-band"),
            (1., 1.5, true, "coarse-order2"),
            (0.25, 1.5, true, "fine-order2"),
            (0.25, 3., true, "fine-fixed-width-order2"),
            (0.5, 2.5, true, "wide-band-order2"),
        ] {
            let mut config = Config::new(id, Solver::F);
            config.distance_only = true;
            let grid = nominal * h;
            config.grid = Some(grid);
            config.band = Some(grid * w);
            config.second_order = order;
            dst.push(run_row(
                config,
                &format!("f-{label}"),
                output,
                trials,
                false,
                false,
            )?);
        }
    }
    if !retime {
        fs::write(output.join("mold/region.svg"), cases::mold_region_svg()?)
            .map_err(|e| e.to_string())?;
        let weld = cases::mold_weld_sweep()?;
        put_json(&output.join("mold/weld-sweep.json"), &json!(weld))?;
        let raw = prepare(Config::new(CaseId::Mold, Solver::Mesh))?;
        let boundaries = cases::mold_boundary_map()?;
        fs::write(
            output.join("mold/boundary-map.svg"),
            seam_svg(&raw, &boundaries),
        )
        .map_err(|e| e.to_string())?;
        put_json(&output.join("mold/boundary-map.json"), &boundaries)?;
    }
    summary(output, &rows, &sweeps)?;
    compact_results(output)?;
    let path = output.join("summary.md");
    let mut markdown = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    markdown.push_str(&render_final_tables(output, "")?);
    fs::write(path, markdown).map_err(|e| e.to_string())
}

pub(super) fn render_final_tables(output: &Path, link_prefix: &str) -> Result<String, String> {
    final_tables::render(output, link_prefix)
}

fn solver_rows() -> [(Solver, &'static str, bool); 6] {
    [
        (Solver::H0, "h0", false),
        (Solver::H1, "h1", false),
        (Solver::H2, "h2", false),
        (Solver::F, "f", false),
        (Solver::F, "f2", true),
        (Solver::Mesh, "mesh", false),
    ]
}

fn primary_config(id: CaseId, solver: Solver) -> Config {
    let mut config = Config::new(id, solver);
    if matches!(id, CaseId::RampPoint | CaseId::LobePoint) {
        config.tess = Tessellation::Good;
    }
    config
}

fn calibration_configs() -> Vec<(Config, String)> {
    let mut rows = Vec::new();
    for id in [
        CaseId::Sphere,
        CaseId::SphereApex,
        CaseId::Ramp,
        CaseId::LobePoint,
        CaseId::Mold,
    ] {
        for solver in [Solver::H0, Solver::H1, Solver::H2] {
            for (m, tag) in [(0.25, "025"), (1., "1"), (4., "4"), (16., "16")] {
                let mut config = Config::new(id, solver);
                config.tess =
                    if matches!(id, CaseId::Sphere | CaseId::SphereApex | CaseId::LobePoint) {
                        Tessellation::Good
                    } else {
                        Tessellation::Cad
                    };
                config.working.max_edge_mm = (id == CaseId::Mold).then(|| working_target(id));
                config.heat.m = m;
                config.distance_only = true;
                rows.push((config, format!("{}-cal-m{tag}", solver.name())));
            }
        }
    }
    rows
}

pub(super) fn tune(output: &Path) -> Result<(), String> {
    // The release matrix writes the same calibration receipts, with timing trials.
    for (config, name) in calibration_configs() {
        run(config, &name, output, 0, false)?;
    }
    Ok(())
}

fn compare_fields(output: &Path, name: &str, rows: &[Row]) -> Result<(), String> {
    let mut comparisons = BTreeMap::new();
    for row in rows {
        for peer in rows {
            if row.name < peer.name
                && let (Some(a), Some(b)) = (&row.field, &peer.field)
            {
                if a.len() != b.len() {
                    return Err("different vertex domains in mold field comparison".into());
                }
                let errors = a.iter().zip(b).map(|(&x, &y)| (x - y).abs()).collect();
                comparisons.insert(
                    format!("{} / {}", row.name, peer.name),
                    abs_stats(errors, nominal_spacing(CaseId::Mold)),
                );
            }
        }
    }
    put_json(
        &output.join("mold").join(format!("{name}.json")),
        &json!(comparisons),
    )
}

fn number(value: &Value, pointer: &str, decimals: usize) -> String {
    value
        .pointer(pointer)
        .and_then(Value::as_f64)
        .map_or_else(|| "—".into(), |n| format!("{n:.decimals$}"))
}

fn percentage(value: &Value, pointer: &str) -> String {
    value
        .pointer(pointer)
        .and_then(Value::as_f64)
        .map_or_else(|| "—".into(), |n| format!("{:.1}", 100. * n))
}

fn timing_phase(value: &Value, pointer: &str) -> String {
    value
        .pointer(pointer)
        .and_then(Value::as_f64)
        .map_or_else(|| "—".into(), |n| format!("{:.3}", n / 1000.))
}

fn rss(value: &Value) -> String {
    value
        .pointer("/timing/peak_rss_bytes")
        .and_then(Value::as_u64)
        .map_or_else(|| "—".into(), |n| format!("{:.1}", n as f64 / 1048576.))
}

fn summary(
    output: &Path,
    rows: &BTreeMap<String, Vec<Row>>,
    sweeps: &BTreeMap<String, Vec<Row>>,
) -> Result<(), String> {
    let host = Command::new("uname")
        .args(["-sm"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let hardware = if cfg!(target_os = "macos") {
        Command::new("system_profiler")
            .arg("SPHardwareDataType")
            .output()
            .ok()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|l| {
                        l.starts_with("Chip:")
                            || l.starts_with("Total Number of Cores:")
                            || l.starts_with("Memory:")
                    })
                    .map(|line| line.split_once(": ").map_or(line, |(_, v)| v))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    } else {
        String::new()
    };
    let mut out = format!(
        "# S1 distance and cusp results\n\nMachine {host}. {hardware}. Timings are release planner wall time across fresh workers. RSS is the largest worker peak across the trials. Load averages and phase timings are in JSON.\n\n"
    );
    out.push_str("Field p95 is absolute vertex error in units of nominal spacing. Crest % uses the full interior area with a measured in-band valley-to-valley crest on analytic scanlines. Rows without analytic scanlines use spaced-tile peaks. Residual % measures the entire cut profile, including the valleys on the passes. Cusp height is in µm.\n");
    for id in CASES.into_iter().chain(FAILURES) {
        let name = id.name();
        writeln!(out, "\n## {name}\n").unwrap();
        writeln!(out, "| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |").unwrap();
        for row in &rows[name] {
            let v = &row.data;
            let field_time = |which: &str| {
                let base = &v["timing"][format!("median_{which}")];
                if base.is_null() {
                    return "—".into();
                }
                let ms: f64 = [
                    "prep_ms",
                    "setup_ms",
                    "factor_ms",
                    "solve_ms",
                    "transfer_ms",
                ]
                .iter()
                .filter_map(|key| base[key].as_f64())
                .sum();
                format!("{:.3}", ms / 1000.)
            };
            let micron = |p: &str| {
                v.pointer(p)
                    .and_then(Value::as_f64)
                    .map_or_else(|| "—".into(), |n| format!("{:.2}", n * 1000.))
            };
            let crest = |phase: &str| {
                let prefix = format!("/{phase}_cusp");
                let ridge = format!("{prefix}/scanline_ridge/fraction_interior_within_20_percent");
                if v.pointer(&ridge).is_some_and(Value::is_number) {
                    percentage(v, &ridge)
                } else {
                    percentage(
                        v,
                        &format!("{prefix}/spacing_scale_peak/area_fraction_within_20_percent"),
                    )
                }
            };
            writeln!(
                out,
                "| [{}]({name}/{}.json) | {} | {} | {} | {} | {} | {} / {} | {} / {} | {} | {} |",
                row.name,
                row.name,
                number(v, "/distance_error/p95_spacing", 3),
                crest("uniform"),
                crest("weighted"),
                format!(
                    "{} / {}",
                    percentage(v, "/uniform_cusp/interior/area_fraction_within_20_percent"),
                    percentage(v, "/weighted_cusp/interior/area_fraction_within_20_percent")
                ),
                format!(
                    "{} / {}",
                    micron("/uniform_cusp/interior/p95_mm"),
                    micron("/weighted_cusp/interior/p95_mm")
                ),
                number(v, "/uniform_levels/passes", 0),
                number(v, "/weighted_levels/passes", 0),
                field_time("unweighted"),
                field_time("weighted"),
                timing_phase(v, "/timing/median_planner_ms"),
                rss(v)
            )
            .unwrap();
        }
        for row in &rows[name] {
            if let Some(error) = row.data.pointer("/error/message").and_then(Value::as_str) {
                writeln!(
                    out,
                    "\n- {} failed at {}. {}. [Figure]({name}/{}.svg)",
                    row.name,
                    row.data
                        .pointer("/error/stage")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown stage"),
                    error,
                    row.name
                )
                .unwrap();
            }
        }
        if let Some(sweep) = sweeps.get(name) {
            let failures = sweep
                .iter()
                .filter(|row| row.data.get("error").is_some())
                .count();
            writeln!(out, "\n[{} sweep receipts]({name}/), {failures} numerical failures. Each failed row has an SVG with the same stem.", sweep.len()).unwrap();
        }
    }
    supplemental_tables(&mut out, rows, sweeps);
    out.push_str("\n[Mold region](mold/region.svg) · [Boundary map](mold/boundary-map.svg) · [Boundary edge receipt](mold/boundary-map.json) · [Mold weld sweep](mold/weld-sweep.json) · [Raw fields](mold/field-comparisons.json) · [Refined fields](mold/work-field-comparisons.json).\n");
    fs::write(output.join("summary.md"), out).map_err(|e| e.to_string())
}

fn supplemental_tables(
    out: &mut String,
    rows: &BTreeMap<String, Vec<Row>>,
    sweeps: &BTreeMap<String, Vec<Row>>,
) {
    for id in [
        CaseId::Sphere,
        CaseId::SphereApex,
        CaseId::RampPoint,
        CaseId::LobePoint,
    ] {
        let name = id.name();
        writeln!(out,"\n### {name} · well-shaped mesh convergence\n\nP95 is absolute vertex distance error in mm. Orders are empirical slopes for doubling analytic sampling density. The F grid stays fixed.\n\n| Solver | 1× p95 | 2× p95 | 4× p95 | 1→2 order | 2→4 order | 4× Eikonal residual abs p95 |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |").unwrap();
        for (_, solver, _) in solver_rows() {
            let find = |n| {
                sweeps[name]
                    .iter()
                    .find(|r| r.name == format!("{solver}-resolution-{n}x"))
            };
            let p95 = |n| {
                find(n).and_then(|r| {
                    r.data
                        .pointer("/distance_error/p95_mm")
                        .and_then(Value::as_f64)
                })
            };
            let show = |x: Option<f64>| x.map_or("—".into(), |v| format!("{v:.4}"));
            let order = |a, b| {
                p95(a)
                    .zip(p95(b))
                    .filter(|(x, y)| *x > 1e-8 && *y > 1e-8)
                    .map(|(x, y)| (x / y).log2())
            };
            writeln!(
                out,
                "| {solver} | {} | {} | {} | {} | {} | {} |",
                show(p95(1)),
                show(p95(2)),
                show(p95(4)),
                show(order(1, 2)),
                show(order(2, 4)),
                find(4).map_or("—".into(), |r| number(
                    &r.data,
                    "/unweighted_local/gradient/relative_abs_p95",
                    4
                ))
            )
            .unwrap();
        }
    }
    writeln!(out,"\n### Shared physical heat-time calibration\n\nFor each mesh the physical time is the multiplier times the squared mean working-edge length. The score is the arithmetic mean of area-weighted absolute gradient p95 over the 15 solver/case pairs. The selected default is m = {DEFAULT_HEAT_M}.\n\n| Multiplier | Successful pairs | Mean abs Eikonal residual p95 |\n| --- | ---: | ---: |").unwrap();
    for tag in ["025", "1", "4", "16"] {
        let suffix = format!("-cal-m{tag}");
        let scores = sweeps
            .values()
            .flatten()
            .filter(|r| r.name.ends_with(&suffix))
            .filter_map(|r| {
                r.data
                    .pointer("/unweighted_local/gradient/relative_abs_p95")
                    .and_then(Value::as_f64)
            })
            .collect::<Vec<_>>();
        let score = if scores.is_empty() {
            "—".into()
        } else {
            format!("{:.4}", scores.iter().sum::<f64>() / scores.len() as f64)
        };
        let label = if tag == "025" { "0.25" } else { tag };
        writeln!(out, "| {label} | {} | {score} |", scores.len()).unwrap();
    }
    writeln!(out,"\n### Mold · source and representation controls\n\n| Row | Working triangles | All-source area mm² | Long low-variation area mm² | Abs gradient error p95 |\n| --- | ---: | ---: | ---: | ---: |").unwrap();
    for row in &rows["mold"] {
        let d = &row.data;
        if row.name.ends_with("mesh") || row.name == "mesh" {
            writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                row.name,
                number(d, "/mesh/topology/triangles", 0),
                number(
                    d,
                    "/unweighted_local/resolution/area_all_seed_vertices_mm2",
                    3
                ),
                number(
                    d,
                    "/unweighted_local/resolution/area_long_low_variation_mm2",
                    3
                ),
                number(d, "/unweighted_local/gradient/relative_abs_p95", 3)
            )
            .unwrap();
        }
    }
    writeln!(out,"\n### Eikonal residual and truth-based jitter\n\nArea-weighted Eikonal residual compares `|∇u|` with one or the local conformal slowness. Direct marching enforces this equation in accepted two-neighbour updates, so the residual favours its own stencil and serves as an internal diagnostic. Truth-based jitter measures within-contour variation after centering the level's analytic distance. The JSON also preserves signed level offset. Independent cusp replay, truth-based offsets and jitter, robustness and resource cost drive solver comparison.\n\n| Case / solver | Physical signed p50 / p95 | Weighted abs p50 / p95 | Jitter p95 mm | Weighted turns >30° |\n| --- | ---: | ---: | ---: | ---: |").unwrap();
    for id in CASES {
        for row in &rows[id.name()] {
            let d = &row.data;
            if d.get("weighted_local").is_some() {
                writeln!(
                    out,
                    "| {} / {} | {} / {} | {} / {} | {} | {} |",
                    id.name(),
                    row.name,
                    number(d, "/unweighted_local/gradient/relative_signed_p50", 3),
                    number(d, "/unweighted_local/gradient/relative_signed_p95", 3),
                    number(d, "/weighted_local/gradient/relative_abs_p50", 3),
                    number(d, "/weighted_local/gradient/relative_abs_p95", 3),
                    number(
                        d,
                        "/unweighted_local/level_jitter/within_level_abs_p95_mm",
                        4
                    ),
                    number(d, "/weighted_levels/kinks_above_30_deg", 0)
                )
                .unwrap();
            }
        }
    }
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn failure_svg(case: &str, name: &str, error: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="980" height="92" viewBox="0 0 980 92"><rect width="980" height="92" fill="#141b23"/><text x="14" y="28" fill="#fff" font-family="monospace">{case} / {name}</text><text x="14" y="58" fill="#ff917f" font-family="monospace">{}</text></svg>"##,
        escape(error)
    )
}

const PALETTE: [&str; 10] = [
    "#363588", "#54449a", "#7555ac", "#9972bd", "#bb88c5", "#ce9eba", "#e1b49d", "#edcc7e",
    "#f3e173", "#90d9ba",
];

type Projection<'a> = &'a dyn Fn(Vec3) -> [f64; 2];

struct View {
    min: [f64; 2],
    size: [f64; 2],
    left: i32,
}

impl View {
    fn new(
        points: &[Vec3],
        project: Projection<'_>,
        left: i32,
        legend_extent: Option<[f64; 2]>,
    ) -> Self {
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for xy in points.iter().map(|&p| project(p)).chain(legend_extent) {
            for axis in 0..2 {
                min[axis] = min[axis].min(xy[axis]);
                max[axis] = max[axis].max(xy[axis]);
            }
        }
        let size = std::array::from_fn(|i| (max[i] - min[i]).max(1e-9));
        Self { min, size, left }
    }
    fn map(&self, xy: [f64; 2]) -> [i32; 2] {
        let scale = (322. / self.size[0]).min(190. / self.size[1]);
        let x = self.left
            + 14
            + (((xy[0] - self.min[0]) * scale) + (322. - self.size[0] * scale) / 2.).round() as i32;
        let y = 251
            - (((xy[1] - self.min[1]) * scale) + (190. - self.size[1] * scale) / 2.).round() as i32;
        [x, y]
    }
}

fn panel(
    out: &mut String,
    case: &Case,
    view: &View,
    title: &str,
    project: Projection<'_>,
    curves: Option<&[levels::Guide]>,
    values: Option<&[f64]>,
    unrolled: bool,
) {
    let mesh = &case.mesh;
    let vertices = mesh.vertices();
    if curves.is_none() {
        let mut paths: [String; 10] = std::array::from_fn(|_| String::new());
        let step = mesh.triangles().len().div_ceil(150).max(1);
        let max = values
            .map_or(1., |f| f.iter().copied().fold(0., f64::max))
            .max(1e-12);
        for tri in mesh.triangles().iter().step_by(step) {
            let xy = tri.map(|i| project(vertices[i as usize]));
            if unrolled
                && (xy[0][1] - xy[1][1]).abs().max((xy[0][1] - xy[2][1]).abs())
                    > view.size[1] * 0.45
            {
                continue;
            }
            let colour = values.map_or(0, |v| {
                let avg = tri.iter().map(|&i| v[i as usize]).sum::<f64>() / 3.;
                (avg / max * 8.).clamp(0., 8.) as usize
            });
            let [a, b, c] = xy.map(|p| view.map(p));
            write!(
                paths[colour],
                "M{} {}L{} {} {} {}Z",
                a[0], a[1], b[0], b[1], c[0], c[1]
            )
            .unwrap();
        }
        for (i, p) in paths.iter().enumerate().filter(|(_, p)| !p.is_empty()) {
            writeln!(
                out,
                r#"<path d="{p}" fill="{}" fill-opacity=".22" stroke="{}" stroke-width=".35"/>"#,
                PALETTE[i], PALETTE[i]
            )
            .unwrap();
        }
    }
    let edges = &case.boundary_edges;
    let mut boundaries = String::new();
    let closed = case
        .boundary_chains
        .iter()
        .filter(|chain| chain.len() > 2 && chain.first() == chain.last())
        .count();
    for &edge in edges.iter().step_by(edges.len().div_ceil(160).max(1)) {
        let [a, b] = edge.map(|i| project(vertices[i as usize]));
        if unrolled && (a[1] - b[1]).abs() > view.size[1] * 0.45 {
            continue;
        }
        let [a, b] = [view.map(a), view.map(b)];
        if a != b {
            write!(boundaries, "M{} {}L{} {}", a[0], a[1], b[0], b[1]).unwrap();
        }
    }
    if !boundaries.is_empty() {
        writeln!(
            out,
            r##"<path d="{boundaries}" stroke="#8497a9" stroke-width=".7" fill="none"/>"##
        )
        .unwrap();
    }
    if let Some(curves) = curves {
        let mut paths: [String; 9] = std::array::from_fn(|_| String::new());
        let count: usize = curves.iter().map(|c| c.points.len()).sum();
        let skip = count.div_ceil(590).max(1);
        let max_level = curves.iter().map(|c| c.level).max().unwrap_or(1).max(1);
        let piece_skip = curves.len().div_ceil(220).max(1);
        for curve in curves.iter().step_by(piece_skip) {
            let destination = &mut paths[(8 * curve.level / max_level).min(8)];
            let mut previous = None;
            let mut last_xy = None;
            let indices = (0..curve.points.len())
                .step_by(skip)
                .chain(curve.points.len().checked_sub(1));
            for i in indices {
                let xy = project(curve.points[i]);
                let at = view.map(xy);
                let split = unrolled
                    && last_xy
                        .is_some_and(|p: [f64; 2]| (p[1] - xy[1]).abs() > view.size[1] * 0.45);
                if previous != Some(at) {
                    let op = if previous.is_none() || split {
                        "M"
                    } else {
                        "L"
                    };
                    write!(destination, "{op}{} {}", at[0], at[1]).unwrap();
                    previous = Some(at);
                }
                last_xy = Some(xy);
            }
        }
        for (i, p) in paths.iter().enumerate().filter(|(_, p)| !p.is_empty()) {
            writeln!(
                out,
                r#"<path d="{p}" fill="none" stroke="{}" stroke-width=".9"/>"#,
                PALETTE[i]
            )
            .unwrap();
        }
    }
    writeln!(
        out,
        r##"<text x="{}" y="53" fill="#bfccd9">{title} · {closed} boundary loops</text>"##,
        view.left + 12
    )
    .unwrap();
}

fn heat_panel(
    out: &mut String,
    view: &View,
    project: Projection<'_>,
    points: &[(Vec3, Option<f64>)],
    cusp: f64,
) {
    // Snap samples into display bins and keep the highest residual in a bin.
    let mut bins = BTreeMap::<[i32; 2], Option<f64>>::new();
    for &(p, h) in points.iter().step_by(points.len().div_ceil(380).max(1)) {
        let at = view.map(project(p)).map(|i| i.div_euclid(6) * 6);
        bins.entry(at)
            .and_modify(|slot| *slot = slot.zip(h).map(|(a, b)| a.max(b)))
            .or_insert(h);
    }
    let mut paths: [String; 10] = std::array::from_fn(|_| String::new());
    for ([x, y], v) in bins {
        let i = v.map_or(9, |h| (h / cusp * 4.).clamp(0., 8.) as usize);
        write!(paths[i], "M{x} {y}h6v6h-6z").unwrap();
    }
    for (i, p) in paths.iter().enumerate().filter(|(_, p)| !p.is_empty()) {
        let color = if i == 9 { "#ff605f" } else { PALETTE[i] };
        writeln!(out, r#"<path d="{p}" fill="{color}"/>"#).unwrap();
    }
    writeln!(
        out,
        r##"<text x="{}" y="53" fill="#bfccd9">Normal residual · 0–2× target</text>"##,
        view.left + 12
    )
    .unwrap();
    for i in 0..9 {
        writeln!(
            out,
            r#"<rect x="{}" y="272" width="18" height="7" fill="{}"/>"#,
            view.left + 12 + i * 18,
            PALETTE[i as usize]
        )
        .unwrap();
    }
}

fn svg(
    case: &Case,
    name: &str,
    curves: Option<&[levels::Guide]>,
    values: Option<&[f64]>,
    cusp_data: Option<&[(Vec3, Option<f64>)]>,
    coverage: Option<&[eval::CoverageCell]>,
    cusp: f64,
    error: &str,
) -> String {
    let lobe = matches!(case.id, CaseId::Lobe | CaseId::LobePoint);
    let has_coverage = coverage.is_some_and(|cells| !cells.is_empty());
    let panels = 1 + i32::from(lobe) + i32::from(cusp_data.is_some()) + i32::from(has_coverage);
    let width = 350 * panels;
    let mut out = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="315" viewBox="0 0 {width} 315" font-family="monospace" font-size="12">
<rect width="{width}" height="315" fill="#141b23"/>
<text x="12" y="25" fill="#f5f7fa">{} / {name}</text>
"##,
        case.id.name()
    );
    let top = |p: Vec3| [p.x, p.y];
    let unwrap = |p: Vec3| case.unrolled(p).unwrap_or([p.x, p.y]);
    let points = case.mesh.vertices();
    let first = View::new(points, &top, 0, None);
    let first_title = if curves.is_some() {
        "Top · distance contours"
    } else {
        "Top · working mesh and field"
    };
    panel(
        &mut out,
        case,
        &first,
        first_title,
        &top,
        curves,
        values,
        false,
    );
    if lobe {
        let view = View::new(points, &unwrap, 350, None);
        panel(
            &mut out,
            case,
            &view,
            "Unrolled · display seam only",
            &unwrap,
            curves,
            values,
            true,
        );
    }
    if let Some(data) = cusp_data {
        let proj: Projection<'_> = if lobe { &unwrap } else { &top };
        let at = View::new(
            points,
            proj,
            350 * (panels - 1 - i32::from(has_coverage)),
            None,
        );
        heat_panel(&mut out, &at, proj, data, cusp);
    }
    if let Some(cells) = coverage.filter(|cells| !cells.is_empty()) {
        let view = View::new(points, &top, 350 * (panels - 1), None);
        coverage_panel(&mut out, &view, cells);
    }
    if !error.is_empty() {
        let clipped: &str = error
            .char_indices()
            .nth(42 * panels as usize)
            .map_or(error, |(i, _)| &error[..i]);
        writeln!(
            out,
            r##"<text x="12" y="300" fill="#ff917f">{}</text>"##,
            escape(clipped)
        )
        .unwrap();
    }
    out.push_str("</svg>\n");
    out
}

fn seam_svg(case: &Case, boundaries: &Value) -> String {
    let top = |p: Vec3| [p.x, p.y];
    let view = View::new(case.mesh.vertices(), &top, 0, None);
    let mut out = r##"<svg xmlns="http://www.w3.org/2000/svg" width="350" height="315" viewBox="0 0 350 315" font-family="monospace" font-size="11">
<rect width="350" height="315" fill="#141b23"/>
<text x="12" y="25" fill="white">Mold · selected region boundary</text>"##.to_owned();
    for (key, color) in [
        ("true_limit_candidate_segments", "#8fd2ef"),
        ("tessellation_seam_candidate_segments", "#ff8062"),
    ] {
        if let Ok(segments) = serde_json::from_value::<Vec<[[f64; 3]; 2]>>(boundaries[key].clone())
        {
            let mut d = String::new();
            for [a, b] in segments {
                let [a, b] = [a, b].map(|p| view.map([p[0], p[1]]));
                if a != b {
                    write!(d, "M{} {}L{} {}", a[0], a[1], b[0], b[1]).unwrap();
                }
            }
            writeln!(
                out,
                r#"<path d="{d}" fill="none" stroke="{color}" stroke-width="1.1"/>"#
            )
            .unwrap();
        }
    }
    out.push_str(
        r##"<text x="12" y="280" fill="#8fd2ef">blue: candidate region limit</text>
<text x="12" y="297" fill="#ff8062">coral: matched tessellation seam</text>
</svg>
"##,
    );
    out
}

fn coverage_panel(out: &mut String, view: &View, cells: &[eval::CoverageCell]) {
    use eval::CoverageClass::*;
    let mut paths: [String; 6] = std::array::from_fn(|_| String::new());
    let colours = [
        "#ff4b55", "#db71ff", "#ffb676", "#8063b7", "#decc64", "#39a9b5",
    ];
    for cell in cells.iter().step_by(cells.len().div_ceil(380).max(1)) {
        let i = match cell.class {
            FittingUncovered => 0,
            TooTightUncovered => 1,
            UnknownUncovered => 2,
            TooTight => 3,
            Penetration => 4,
            HighResidual => 5,
        };
        let [x, y] = view.map([cell.p.x, cell.p.y]);
        write!(paths[i], "M{x} {y}h5v5h-5z").unwrap();
    }
    for (d, color) in paths.iter().zip(colours).filter(|(d, _)| !d.is_empty()) {
        writeln!(out, r#"<path d="{d}" fill="{color}"/>"#).unwrap();
    }
    writeln!(out,r##"<text x="{}" y="53" fill="#bfccd9">Coverage and tool fit</text>
<text x="{}" y="273" fill="#ff4b55">red: uncovered, fit</text><text x="{}" y="290" fill="#db71ff">violet: too tight</text>
<text x="{}" y="273" fill="#ffb676">orange: fit uncertain</text><text x="{}" y="290" fill="#decc64">yellow: penetration</text>"##,
        view.left+12,view.left+12,view.left+12,view.left+169,view.left+169).unwrap();
}
