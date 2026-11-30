#![forbid(unsafe_code)]

mod cases;
mod eval;
mod fmm_band;
mod fmm_mesh;
mod heat;
mod levels;
mod local_metrics;
mod mesh_prep;
mod metric;
mod remesh;
mod report;

use cases::{Case, CaseId, Tessellation};
use chipwise_geom::{TriMesh, Vec3};
use fmm_band::BandOptions;
use heat::{Boundary, HeatOptions};
use mesh_prep::WorkingOptions;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{env, fs, path::PathBuf, process::Command, time::Instant};

#[derive(Clone, Default)]
pub struct Seeds {
    pub vertices: Vec<u32>,
    pub edges: Vec<[u32; 2]>,
    pub points: Vec<Vec3>,
}

#[derive(Clone, Copy)]
pub struct SurfaceField<'a> {
    pub mesh: &'a TriMesh,
    pub seeds: &'a Seeds,
    /// Multiply line elements by this positive scalar. None gives millimetres.
    pub scale: Option<&'a [f64]>,
}

pub struct Field {
    pub values: Vec<f64>,
    pub timing: Timing,
    pub diagnostics: Value,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Timing {
    pub prep_ms: f64,
    pub setup_ms: f64,
    pub factor_ms: f64,
    pub solve_ms: f64,
    pub transfer_ms: f64,
}

#[derive(Clone, Copy)]
pub struct Sample {
    pub p: Vec3,
    pub n: Vec3,
    pub area: f64,
    pub boundary_mm: f64,
    pub key: [i32; 2],
}

#[derive(Clone, Copy)]
pub enum Tool {
    Ball {
        radius: f64,
    },
    Bull {
        radius: f64,
        corner: f64,
        tilt_rad: f64,
    },
}

impl Tool {
    pub fn axis(self) -> Vec3 {
        match self {
            Self::Ball { .. } => Vec3::Z,
            Self::Bull { tilt_rad, .. } => {
                let (s, c) = tilt_rad.sin_cos();
                Vec3::new(
                    s * std::f64::consts::FRAC_1_SQRT_2,
                    s * std::f64::consts::FRAC_1_SQRT_2,
                    c,
                )
            }
        }
    }
}

impl CaseId {
    pub fn tool(self) -> Tool {
        if matches!(self, Self::RampTilted) {
            Tool::Bull {
                radius: 5.,
                corner: 1.,
                tilt_rad: 20_f64.to_radians(),
            }
        } else {
            Tool::Ball { radius: 3. }
        }
    }

    pub fn cusp(self) -> f64 {
        if matches!(self, Self::RampTilted) {
            0.005
        } else {
            0.01
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Solver {
    H0,
    H1,
    H2,
    F,
    Mesh,
    Parallel,
    Ref,
    RefMesh,
}

impl Solver {
    const PRIMARY: [Self; 5] = [Self::H0, Self::H1, Self::H2, Self::F, Self::Mesh];

    fn name(self) -> &'static str {
        match self {
            Self::H0 => "h0",
            Self::H1 => "h1",
            Self::H2 => "h2",
            Self::F => "f",
            Self::Mesh => "mesh",
            Self::Parallel => "parallel",
            Self::Ref => "refined",
            Self::RefMesh => "refined-mesh",
        }
    }

    fn parse(name: &str) -> Result<Self, String> {
        Self::PRIMARY
            .into_iter()
            .chain([Self::Parallel, Self::Ref, Self::RefMesh])
            .find(|solver| solver.name() == name)
            .ok_or_else(|| format!("unknown solver {name}"))
    }
}

#[derive(Clone, Copy)]
struct Config {
    id: CaseId,
    solver: Solver,
    tess: Tessellation,
    opened: bool,
    refinement: usize,
    weld: f64,
    heat: HeatOptions,
    grid: Option<f64>,
    band: Option<f64>,
    second_order: bool,
    distance_only: bool,
    diagnostic_levels: bool,
    swept_metric: bool,
    constrained_poisson: bool,
    prepared_step: Option<f64>,
    working: WorkingOptions,
    isolate_remesh: bool,
    local_heat_time: bool,
}

impl Config {
    fn new(id: CaseId, solver: Solver) -> Self {
        Self {
            id,
            solver,
            tess: Tessellation::Cad,
            opened: matches!(id, CaseId::Seam),
            refinement: 1,
            weld: if matches!(id, CaseId::Sliver | CaseId::Seam) {
                0.
            } else {
                0.005
            },
            heat: HeatOptions {
                m: DEFAULT_HEAT_M,
                boundary: Boundary::Neumann,
                time: None,
            },
            grid: None,
            band: None,
            second_order: false,
            distance_only: false,
            diagnostic_levels: false,
            swept_metric: false,
            constrained_poisson: false,
            prepared_step: None,
            working: WorkingOptions::default(),
            isolate_remesh: false,
            local_heat_time: false,
        }
    }

    fn args(self) -> Vec<String> {
        let mut args = vec![
            self.id.name().into(),
            self.solver.name().into(),
            "--tess".into(),
            self.tess.name().into(),
            "--weld".into(),
            self.weld.to_string(),
            "--refine".into(),
            self.refinement.to_string(),
            "--heat-m".into(),
            self.heat.m.to_string(),
            "--bc".into(),
            bc_name(self.heat.boundary).into(),
        ];
        for (flag, present) in [
            ("--opened", self.opened),
            ("--second-order", self.second_order),
            ("--distance-only", self.distance_only),
            ("--diagnostic-levels", self.diagnostic_levels),
            ("--swept-metric", self.swept_metric),
            ("--constrained-poisson", self.constrained_poisson),
            ("--true-boundary", self.working.true_boundary_only),
            ("--bridge-seams", self.working.bridge_seams),
            ("--isolate-remesh", self.isolate_remesh),
            ("--local-heat-time", self.local_heat_time),
        ] {
            if present {
                args.push(flag.into());
            }
        }
        for (flag, value) in [
            ("--grid", self.grid),
            ("--band", self.band),
            ("--remesh-edge", self.prepared_step),
            ("--work-edge", self.working.max_edge_mm),
            ("--heat-time-mm2", self.heat.time),
        ] {
            if let Some(value) = value {
                args.extend([flag.into(), value.to_string()]);
            }
        }
        args
    }

    fn band_options(self) -> BandOptions {
        let h = self.grid.unwrap_or_else(|| nominal_spacing(self.id) * 0.5);
        BandOptions {
            h,
            width: self.band.unwrap_or(h * 1.5),
            second_order: self.second_order,
        }
    }

    fn to_json(self) -> Value {
        let band = self.band_options();
        json!({
            "tessellation":self.tess.name(), "opened_seams":self.opened,
            "refinement":self.refinement, "weld_mm":self.weld,
            "heat_m": self.heat.m, "heat_time_mm2_override": self.heat.time,
            "heat_boundary": bc_name(self.heat.boundary),
            "work_max_edge_mm": self.working.max_edge_mm, "true_boundary_only":self.working.true_boundary_only,
            "bridge_seams":self.working.bridge_seams, "isolate_remesh":self.isolate_remesh,
            "local_heat_time":self.local_heat_time,
            "band_h_mm":band.h, "band_halfwidth_mm":band.width,
            "band_order": if band.second_order {2} else {1},
            "h1_target_edge_mm": self.prepared_step.unwrap_or_else(|| {
                let h = nominal_spacing(self.id);
                if matches!(self.solver, Solver::Ref | Solver::RefMesh) { h / 4. } else { h }
            }),
            "distance_only":self.distance_only, "diagnostic_levels":self.diagnostic_levels, "swept_metric":self.swept_metric, "constrained_poisson":self.constrained_poisson
        })
    }
}

fn bc_name(bc: Boundary) -> &'static str {
    match bc {
        Boundary::Neumann => "neumann",
        Boundary::Dirichlet => "dirichlet",
        Boundary::Average => "average",
    }
}

fn nominal_spacing(id: CaseId) -> f64 {
    let radius = match id.tool() {
        Tool::Ball { radius } => radius,
        Tool::Bull { corner, .. } => corner,
    };
    (8. * id.cusp() * radius).sqrt()
}

// Chosen on the common-time calibration matrix in the decision record.
const DEFAULT_HEAT_M: f64 = 1.;

fn working_target(id: CaseId) -> f64 {
    nominal_spacing(id)
}

fn heat_time(mesh: &TriMesh, options: HeatOptions) -> f64 {
    if let Some(time) = options.time {
        return time;
    }
    // Use the same working-domain mean edge for every solver, prior to
    // remeshing or intrinsic flips.
    let edges = mesh.edge_adjacency();
    let total: f64 = edges
        .iter()
        .map(|e| {
            let [a, b] = e.vertices.map(|i| mesh.vertices()[i as usize]);
            a.distance(b)
        })
        .sum();
    let h = total / edges.len().max(1) as f64;
    options.m * h * h
}

fn weighted_time(mesh: &TriMesh, scale: Option<&[f64]>, physical: f64) -> f64 {
    let Some(scale) = scale else {
        return physical;
    };
    let mut area = 0.;
    let mut area_scale_sq = 0.;
    for (i, ids) in mesh.triangles().iter().enumerate() {
        let a = mesh.triangle_area(i as u32).unwrap_or_default();
        let q = ids.iter().map(|&v| scale[v as usize]).sum::<f64>() / 3.;
        area += a;
        area_scale_sq += a * q * q;
    }
    physical * area_scale_sq / area.max(f64::MIN_POSITIVE)
}

fn solve(config: Config, input: SurfaceField<'_>) -> Result<Field, String> {
    let field = match config.solver {
        Solver::H0 | Solver::H2 if config.constrained_poisson => {
            heat::solve_source_constrained(input, config.solver == Solver::H2, config.heat)
        }
        Solver::H0 => heat::solve(input, false, config.heat),
        Solver::H1 => remesh::solve(
            input,
            config.prepared_step.unwrap_or(nominal_spacing(config.id)),
            config.heat,
            false,
        ),
        Solver::H2 => heat::solve(input, true, config.heat),
        Solver::F => fmm_band::solve(input, config.band_options()),
        Solver::Mesh => fmm_mesh::solve(input),
        Solver::Ref => remesh::solve(
            input,
            config
                .prepared_step
                .unwrap_or(nominal_spacing(config.id) / 4.),
            config.heat,
            true,
        ),
        Solver::RefMesh => {
            let geometry = remesh::Remesh::new(
                input.mesh,
                input.seeds,
                config
                    .prepared_step
                    .unwrap_or(nominal_spacing(config.id) / 4.),
            )?;
            let mut field = geometry.solve_with(input.scale, fmm_mesh::solve)?;
            field.timing.setup_ms += geometry.setup_ms();
            Ok(field)
        }
        Solver::Parallel => unreachable!("parallel is an independent pose generator"),
    }?;
    validate(field, input.mesh)
}

fn validate(field: Field, mesh: &TriMesh) -> Result<Field, String> {
    if field.values.len() != mesh.vertices().len() {
        return Err("solver returned the wrong number of vertex values".into());
    }
    let nonfinite = field.values.iter().filter(|d| !d.is_finite()).count();
    if nonfinite != 0 {
        return Err(format!(
            "{nonfinite} of {} vertices have no finite arrival",
            field.values.len()
        ));
    }
    Ok(field)
}

fn elapsed(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}

#[derive(Default)]
struct Plan {
    unweighted: Option<Field>,
    weighted: Option<Field>,
    spacing: Option<metric::Spacing>,
    uniform_levels: Option<levels::LevelSets>,
    weighted_levels: Option<levels::LevelSets>,
    error: Option<(String, String)>,
    metric_ms: f64,
    levels_ms: f64,
    total_ms: f64,
}

fn plan(config: Config, case: &Case) -> Plan {
    let start = Instant::now();
    let mut result = Plan::default();
    if config.solver == Solver::Parallel {
        return result;
    }
    let mut stage = "unweighted field";
    let work = (|| -> Result<(), String> {
        let input = SurfaceField {
            mesh: &case.mesh,
            seeds: &case.seeds,
            scale: None,
        };
        let mut prepare_ms = 0.;
        let heat_solver = matches!(
            config.solver,
            Solver::H0 | Solver::H1 | Solver::H2 | Solver::Ref
        );
        let start = Instant::now();
        let physical_time =
            (heat_solver && !config.local_heat_time).then(|| heat_time(input.mesh, config.heat));
        prepare_ms += elapsed(start);
        let mut grid = None;
        let mut remeshed = None;
        if !config.distance_only && !is_failure(config.id) {
            match config.solver {
                Solver::F => {
                    let options = config.band_options();
                    let start = Instant::now();
                    grid = Some(fmm_band::BandGrid::build(
                        input.mesh,
                        options.h,
                        options.width,
                    )?);
                    prepare_ms += elapsed(start);
                }
                Solver::H1 => {
                    let target = config.prepared_step.unwrap_or(nominal_spacing(config.id));
                    let geometry = remesh::Remesh::new(input.mesh, input.seeds, target)?;
                    prepare_ms += geometry.setup_ms();
                    remeshed = Some(geometry);
                }
                _ => {}
            }
        }
        let calculate = |scale, prep: f64| -> Result<Field, String> {
            let input = SurfaceField { scale, ..input };
            let mut config = config;
            let start = Instant::now();
            config.heat.time = physical_time.map(|t| weighted_time(input.mesh, scale, t));
            let metric_time_ms = elapsed(start);
            let mut field =
                if config.isolate_remesh && config.solver == Solver::H1 && scale.is_none() {
                    let target = config.prepared_step.unwrap_or(nominal_spacing(config.id));
                    let prepared;
                    let geometry = match &remeshed {
                        Some(existing) => existing,
                        None => {
                            prepared = remesh::Remesh::new(input.mesh, input.seeds, target)?;
                            &prepared
                        }
                    };
                    let mut field = geometry.solve(scale, config.heat, false)?;
                    let legacy = HeatOptions {
                        m: 1.,
                        time: None,
                        ..config.heat
                    };
                    let equal_one = HeatOptions {
                        time: Some(heat_time(input.mesh, legacy)),
                        ..legacy
                    };
                    let measure = |options| {
                        geometry.measure_unweighted(input.mesh, options, |p| case.truth(p))
                    };
                    field.diagnostics["isolation"] = json!({
                        "legacy_local_m1": measure(legacy)?,
                        "common_m1": measure(equal_one)?,
                        "common_default": measure(config.heat)?
                    });
                    if remeshed.is_none() {
                        field.timing.setup_ms += geometry.setup_ms();
                    }
                    field
                } else if let Some(grid) = &grid {
                    grid.solve(input, config.second_order)?
                } else if let Some(remeshed) = &remeshed {
                    remeshed.solve(scale, config.heat, false)?
                } else {
                    solve(config, input)?
                };
            field.timing.setup_ms += prep + metric_time_ms;
            validate(field, input.mesh)
        };
        result.unweighted = Some(calculate(None, prepare_ms)?);
        if config.distance_only {
            if config.diagnostic_levels {
                stage = "level extraction";
                let t = Instant::now();
                result.uniform_levels = Some(levels::extract(
                    input.mesh,
                    &result.unweighted.as_ref().unwrap().values,
                    nominal_spacing(config.id),
                )?);
                result.levels_ms = elapsed(t);
            }
            return Ok(());
        }
        if is_failure(config.id) {
            stage = "level extraction";
            let t = Instant::now();
            result.uniform_levels = Some(levels::extract(
                input.mesh,
                &result.unweighted.as_ref().unwrap().values,
                nominal_spacing(config.id),
            )?);
            result.levels_ms = elapsed(t);
            return Ok(());
        }
        stage = "metric";
        let t = Instant::now();
        let field = &result.unweighted.as_ref().unwrap().values;
        result.spacing = Some(if config.swept_metric {
            metric::spacing_swept(case, field)?
        } else {
            metric::spacing(case, field)?
        });
        result.metric_ms = elapsed(t);
        let spacing = result.spacing.as_ref().unwrap();
        stage = "weighted field";
        result.weighted = Some(calculate(Some(&spacing.scale), 0.)?);
        stage = "level extraction";
        let t = Instant::now();
        result.uniform_levels = Some(levels::extract(
            input.mesh,
            &result.unweighted.as_ref().unwrap().values,
            spacing.uniform_mm,
        )?);
        result.weighted_levels = Some(levels::extract(
            input.mesh,
            &result.weighted.as_ref().unwrap().values,
            1.,
        )?);
        result.levels_ms = elapsed(t);
        Ok(())
    })();
    if let Err(error) = work {
        result.error = Some((stage.into(), error));
    }
    result.total_ms = elapsed(start);
    result
}

fn is_failure(id: CaseId) -> bool {
    matches!(
        id,
        CaseId::Sliver
            | CaseId::Seam
            | CaseId::Degenerate
            | CaseId::NonManifold
            | CaseId::Crease
            | CaseId::Fin
            | CaseId::Hole
            | CaseId::Disjoint
            | CaseId::Unseeded
    )
}

#[derive(Serialize, Deserialize, Default)]
struct Trial {
    prep_ms: f64,
    unweighted: Option<Timing>,
    weighted: Option<Timing>,
    metric_ms: f64,
    levels_ms: f64,
    planner_ms: f64,
    peak_rss_bytes: Option<u64>,
    load_before: Option<[f64; 3]>,
}

fn trial(result: &Plan, prep_ms: f64) -> Trial {
    Trial {
        prep_ms,
        unweighted: result.unweighted.as_ref().map(|f| f.timing),
        weighted: result.weighted.as_ref().map(|f| f.timing),
        metric_ms: result.metric_ms,
        levels_ms: result.levels_ms,
        planner_ms: prep_ms + result.total_ms,
        ..Trial::default()
    }
}

fn prepare(config: Config) -> Result<Case, String> {
    let mut working = config.working;
    working.retain_oracle = config.id == CaseId::Mold;
    cases::prepare_with(
        config.id,
        config.tess,
        config.opened,
        config.refinement,
        config.weld,
        working,
    )
}

fn load_average() -> Option<[f64; 3]> {
    if let Ok(proc) = fs::read_to_string("/proc/loadavg") {
        let mut loads = proc.split_whitespace().filter_map(|s| s.parse().ok());
        return Some([loads.next()?, loads.next()?, loads.next()?]);
    }
    let output = Command::new("uptime").output().ok()?;
    let uptime = String::from_utf8(output.stdout).ok()?;
    parse_uptime_load(&uptime)
}

fn parse_uptime_load(uptime: &str) -> Option<[f64; 3]> {
    let (_, suffix) = uptime
        .split_once("load averages:")
        .or_else(|| uptime.split_once("load average:"))?;
    let mut loads = suffix
        .split_whitespace()
        .filter_map(|s| s.trim_end_matches(',').parse().ok());
    Some([loads.next()?, loads.next()?, loads.next()?])
}

fn benchmark(config: Config, count: usize) -> Result<Value, String> {
    if count == 0 || config.solver == Solver::Parallel {
        return Ok(Value::Null);
    }
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let mut trials = Vec::new();
    for _ in 0..count {
        let load = load_average();
        let output = Command::new(&exe)
            .arg("__trial")
            .args(config.args())
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "timing worker exited {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let mut trial: Trial = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
        trial.load_before = load;
        trials.push(trial);
    }
    let median = |f: fn(&Trial) -> f64| {
        let mut values: Vec<_> = trials.iter().map(f).collect();
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    };
    let median_field = |metric: fn(&Trial) -> Option<Timing>| {
        let values: Vec<_> = trials.iter().filter_map(metric).collect();
        if values.len() == trials.len() {
            let phase = |f: fn(&Timing) -> f64| {
                let mut numbers: Vec<_> = values.iter().map(f).collect();
                numbers.sort_by(f64::total_cmp);
                numbers[numbers.len() / 2]
            };
            Some(Timing {
                prep_ms: phase(|t| t.prep_ms),
                setup_ms: phase(|t| t.setup_ms),
                factor_ms: phase(|t| t.factor_ms),
                solve_ms: phase(|t| t.solve_ms),
                transfer_ms: phase(|t| t.transfer_ms),
            })
        } else {
            None
        }
    };
    Ok(json!({
        "median_planner_ms":median(|t| t.planner_ms), "median_prep_ms":median(|t| t.prep_ms),
        "median_metric_ms":median(|t| t.metric_ms), "median_levels_ms":median(|t| t.levels_ms),
        "median_unweighted":median_field(|t| t.unweighted), "median_weighted":median_field(|t| t.weighted),
        "peak_rss_bytes":trials.iter().filter_map(|t|t.peak_rss_bytes).max(), "trials":trials
    }))
}

fn parse_config(args: &[String]) -> Result<(Config, PathBuf, usize), String> {
    let id = args.first().ok_or("missing case")?;
    let id = CaseId::parse(id)?;
    let solver = Solver::parse(args.get(1).ok_or("missing solver")?)?;
    let mut config = Config::new(id, solver);
    let mut output = PathBuf::from("results");
    let mut trials = 3;
    let mut flags = args[2..].iter().map(String::as_str);
    while let Some(flag) = flags.next() {
        match flag {
            "--opened" => config.opened = true,
            "--second-order" => config.second_order = true,
            "--distance-only" => config.distance_only = true,
            "--diagnostic-levels" => {
                config.distance_only = true;
                config.diagnostic_levels = true;
            }
            "--true-boundary" => config.working.true_boundary_only = true,
            "--bridge-seams" => {
                config.working.bridge_seams = true;
                config.working.true_boundary_only = true;
            }
            "--isolate-remesh" => config.isolate_remesh = true,
            "--local-heat-time" => config.local_heat_time = true,
            "--swept-metric" => config.swept_metric = true,
            "--constrained-poisson" => config.constrained_poisson = true,
            _ => {
                let value = flags
                    .next()
                    .ok_or_else(|| format!("missing value for {flag}"))?;
                match flag {
                    "--tess" => {
                        config.tess = match value {
                            "good" => Tessellation::Good,
                            "cad" => Tessellation::Cad,
                            "strip" => Tessellation::Strip,
                            "unstructured" => Tessellation::Unstructured,
                            _ => {
                                return Err(
                                    "--tess expects good, cad, strip or unstructured".into()
                                );
                            }
                        }
                    }
                    "--bc" => {
                        config.heat.boundary = match value {
                            "neumann" => Boundary::Neumann,
                            "dirichlet" => Boundary::Dirichlet,
                            "average" => Boundary::Average,
                            _ => return Err("unknown heat boundary condition".into()),
                        }
                    }
                    "--heat-m" => config.heat.m = positive(value)?,
                    "--heat-time-mm2" => config.heat.time = Some(positive(value)?),
                    "--work-edge" => config.working.max_edge_mm = Some(positive(value)?),
                    "--weld" => config.weld = if value == "0" { 0. } else { positive(value)? },
                    "--grid" => config.grid = Some(positive(value)?),
                    "--band" => config.band = Some(positive(value)?),
                    "--remesh-edge" => config.prepared_step = Some(positive(value)?),
                    "--refine" => {
                        config.refinement = value
                            .parse::<usize>()
                            .ok()
                            .filter(|i| (1..=4).contains(i))
                            .ok_or("--refine expects 1 through 4")?
                    }
                    "--trials" => trials = parse_trials(value)?,
                    "--output" => output = PathBuf::from(value),
                    _ => return Err(format!("unknown option {flag}")),
                }
            }
        }
    }
    Ok((config, output, trials))
}

fn parse_trials(value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .ok()
        .filter(|i| (0..=9).contains(i))
        .ok_or_else(|| "--trials expects 0 through 9".into())
}

fn positive(value: &str) -> Result<f64, String> {
    value
        .parse::<f64>()
        .ok()
        .filter(|d| d.is_finite() && *d > 0.)
        .ok_or_else(|| format!("expected a positive number, got {value}"))
}

const CASES: [CaseId; 8] = CaseId::MAIN;
const FAILURES: [CaseId; 9] = CaseId::FAILURES;

fn main_result(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("run") => {
            let (config, output, trials) = parse_config(&args[1..])?;
            report::run(config, config.solver.name(), &output, trials, true)?;
        }
        Some("all") => {
            let mut output = PathBuf::from("results");
            let mut trials = 3;
            let mut retime = false;
            let mut flags = args[1..].iter().map(String::as_str);
            while let Some(flag) = flags.next() {
                match flag {
                    "--output" => output = PathBuf::from(flags.next().ok_or("--output needs a directory")?),
                    "--trials" => trials = parse_trials(flags.next().ok_or("--trials needs a count")?)?,
                    "--retime" => retime = true,
                    _ => return Err(format!("unknown all option {flag}")),
                }
            }
            if retime && trials == 0 { return Err("--retime needs at least one worker trial".into()); }
            report::all(&output, trials, retime)?;
        }
        Some("tables") if (2..=3).contains(&args.len()) => {
            let prefix = args.get(2).map_or("", String::as_str);
            print!("{}", report::render_final_tables(std::path::Path::new(&args[1]), prefix)?);
        }
        Some("compact") if args.len() == 2 => {
            report::compact_results(std::path::Path::new(&args[1]))?;
        }
        Some("tune") => {
            let mut output = PathBuf::from("calibration");
            if args.len() == 3 && args[1] == "--output" { output = PathBuf::from(&args[2]); }
            else if args.len() != 1 { return Err("usage: s1 tune [--output DIR]".into()); }
            report::tune(&output)?;
        }
        Some("__trial") => {
            let (config, _, _) = parse_config(&args[1..])?;
            let t = Instant::now();
            let case = prepare(config);
            let prep_ms = elapsed(t);
            let mut timings = case.as_ref().map(|case|trial(&plan(config, case), prep_ms)).unwrap_or(Trial {
                prep_ms, planner_ms: prep_ms, ..Trial::default()
            });
            timings.peak_rss_bytes = nix::sys::resource::getrusage(nix::sys::resource::UsageWho::RUSAGE_SELF)
                .ok()
                .and_then(|usage| u64::try_from(usage.max_rss()).ok())
                .map(|rss| if cfg!(target_os = "linux") { rss * 1024 } else { rss });
            println!("{}", serde_json::to_string(&timings).map_err(|e|e.to_string())?);
        }
        _ => return Err("usage: s1 run <case> <h0|h1|h2|f|mesh|parallel|refined> [options] | s1 all [--output DIR] [--trials N] [--retime]".into()),
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    // The evaluator uses a small fixed worker pool. All planner solves use one core.
    if let Err(error) = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build_global()
    {
        eprintln!("rayon: {error}");
        return std::process::ExitCode::FAILURE;
    }
    match main_result(&env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("s1: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod distance_tests {
    use super::*;

    // Regression ceilings for the CAD tessellations, in mm. The mold and
    // cutter-replay gates are stricter and independent of these ceilings.
    fn distance_regression(id: CaseId, ceilings: &[(Solver, bool, f64, f64)]) {
        let case = prepare(Config::new(id, Solver::H0)).unwrap();
        let input = SurfaceField {
            mesh: &case.mesh,
            seeds: &case.seeds,
            scale: None,
        };
        for &(solver, second_order, p95_ceiling, max_ceiling) in ceilings {
            let mut config = Config::new(id, solver);
            config.second_order = second_order;
            let field = solve(config, input)
                .unwrap_or_else(|error| panic!("{} {}: {error}", id.name(), solver.name()));
            let mut errors: Vec<_> = field
                .values
                .into_iter()
                .zip(case.mesh.vertices())
                .map(|(distance, &point)| (distance - case.truth(point).unwrap()).abs())
                .collect();
            errors.sort_by(f64::total_cmp);
            let p95 = errors[((errors.len() - 1) as f64 * 0.95).ceil() as usize];
            let max = errors[errors.len() - 1];
            assert!(
                p95 <= p95_ceiling && max <= max_ceiling,
                "{} {} (second_order={second_order}) p95={p95:.6} mm max={max:.6} mm; ceilings {p95_ceiling:.3}/{max_ceiling:.3} mm",
                id.name(),
                solver.name()
            );
        }
    }

    #[test]
    fn load_average_matches_macos_and_coreutils() {
        let expected = Some([18.8, 19.2, 28.7]);
        assert_eq!(
            parse_uptime_load("2:40, load averages: 18.8 19.2 28.7"),
            expected
        );
        assert_eq!(
            parse_uptime_load("2:40, load average: 18.8, 19.2, 28.7"),
            expected
        );
        assert_eq!(parse_uptime_load("2:40: load average unavailable"), None);
    }

    #[test]
    fn all_fields_against_great_circle() {
        distance_regression(
            CaseId::Sphere,
            &[
                (Solver::H0, false, 0.050, 0.080),
                (Solver::H1, false, 0.150, 0.550),
                (Solver::H2, false, 0.030, 0.045),
                (Solver::F, false, 1.900, 2.200),
                (Solver::F, true, 0.600, 1.000),
                (Solver::Mesh, false, 0.020, 0.070),
            ],
        );
    }

    #[test]
    fn all_fields_against_unfolded_ramp() {
        distance_regression(
            CaseId::Ramp,
            &[
                (Solver::H0, false, 0.015, 0.060),
                (Solver::H1, false, 0.600, 0.800),
                (Solver::H2, false, 0.320, 0.450),
                (Solver::F, false, 3.700, 3.800),
                (Solver::F, true, 0.450, 0.650),
                (Solver::Mesh, false, 0.002, 0.004),
            ],
        );
    }
}
