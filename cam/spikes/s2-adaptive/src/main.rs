mod cases;
mod eval;
mod kernel_front;
mod kernel_raster;
mod motion_time;
mod output;
mod periodic;
mod problem;

use eval::{Evaluation, Metrics};
use nix::sys::resource::{UsageWho, getrusage};
use nix::sys::time::TimeValLike;
use problem::{ChartProblem, Domain, Kind, Metric, Move, Path, Point};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path as FsPath, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const OUTPUT_LIMIT: u64 = 5 * 1024 * 1024;
const DEFAULT_TIMEOUT_S: u64 = 120;

#[derive(Clone, Copy)]
enum FrontMode {
    Converted,
    Unconverted,
    Calibrated,
    Roughing { omit_empty: bool },
}

#[derive(Clone, Copy)]
enum Kernel {
    Front { stock: bool, mode: FrontMode },
    Raster { resolution: usize },
}

impl Kernel {
    const fn front(stock: bool) -> Self {
        Self::Front {
            stock,
            mode: FrontMode::Converted,
        }
    }

    const fn unconverted(stock: bool) -> Self {
        Self::Front {
            stock,
            mode: FrontMode::Unconverted,
        }
    }
}

#[derive(Clone)]
struct Variant {
    kernel: Kernel,
    target: Option<f64>,
    metric: bool,
    calibrated_native_cap: Option<f64>,
    always_stay_down: bool,
}

impl Variant {
    fn label(&self) -> String {
        let mut id = match self.kernel {
            Kernel::Front { stock, mode } => {
                let name = if stock { "stock-front" } else { "front" };
                let suffix = match mode {
                    FrontMode::Converted => "",
                    FrontMode::Unconverted => "-unconverted",
                    FrontMode::Calibrated => "-calibrated",
                    FrontMode::Roughing { omit_empty: true } => "-roughing-omit",
                    FrontMode::Roughing { omit_empty: false } => "-roughing-keep",
                };
                format!("{name}{suffix}")
            }
            Kernel::Raster { resolution } => format!("raster{resolution}"),
        };
        if self.always_stay_down {
            id.push_str("-always-stay-down");
        }
        if let Some(angle) = self.target {
            id.push_str(&format!("-{angle}"));
        }
        if self.metric {
            id.push_str("-metric");
        }
        id
    }

    fn native_cap(&self, p: &ChartProblem) -> Option<f64> {
        let Kernel::Front { stock, mode } = self.kernel else {
            return None;
        };
        match mode {
            FrontMode::Unconverted => Some(p.target_deg),
            FrontMode::Calibrated => self.calibrated_native_cap,
            _ => Some(kernel_front::native_cap_deg(p, stock)),
        }
    }

    fn plan(&self, p: &ChartProblem) -> Path {
        let result = match self.kernel {
            Kernel::Front {
                stock,
                mode: FrontMode::Converted,
            } => kernel_front::run(p, stock),
            Kernel::Front {
                stock,
                mode: FrontMode::Unconverted | FrontMode::Calibrated,
            } => kernel_front::run_native(
                p,
                stock,
                self.native_cap(p)
                    .expect("calibration selected before worker"),
            ),
            Kernel::Front {
                stock,
                mode: FrontMode::Roughing { omit_empty },
            } => kernel_front::run_roughing(p, stock, omit_empty),
            Kernel::Raster { resolution } if self.always_stay_down => {
                kernel_raster::run_always_stay_down(p, resolution)
            }
            Kernel::Raster { resolution } => kernel_raster::run(p, resolution),
        };
        result.unwrap_or_else(|failure| Path {
            failure: Some(failure),
            ..Path::default()
        })
    }
}

#[derive(Serialize)]
struct CalibrationSample {
    native_cap_deg: f64,
    screening_p95_deg: Option<f64>,
    full_resolution_p95_deg: Option<f64>,
    planner_failure_levels: usize,
}

fn calibration(problems: &[ChartProblem], stock: bool) -> (f64, Vec<CalibrationSample>) {
    let target = problems[0].target_deg;
    let shell = matches!(problems[0].domain, Domain::Periodic { .. });
    let equivalent = kernel_front::native_cap_deg(&problems[0], stock);
    let mut caps = vec![
        (equivalent - 16.).max(45.),
        equivalent,
        (equivalent + 16.).min(170.),
        170.,
    ];
    caps.sort_by(f64::total_cmp);
    caps.dedup();
    let run = |cap| {
        problems
            .iter()
            .map(|p| {
                kernel_front::run_native(p, stock, cap).unwrap_or_else(|failure| Path {
                    failure: Some(failure),
                    ..Path::default()
                })
            })
            .collect::<Vec<_>>()
    };
    let screen = |cap| {
        let paths = run(cap);
        CalibrationSample {
            native_cap_deg: cap,
            screening_p95_deg: eval::calibration_p95(problems.iter().zip(&paths), shell, false),
            full_resolution_p95_deg: None,
            planner_failure_levels: paths.iter().filter(|p| p.failure.is_some()).count(),
        }
    };
    let error = |angle: Option<f64>| angle.map_or(f64::INFINITY, |a| (a - target).abs());
    let mut trials: Vec<_> = caps.iter().copied().map(screen).collect();
    let best = (0..trials.len())
        .min_by(|&a, &b| {
            error(trials[a].screening_p95_deg).total_cmp(&error(trials[b].screening_p95_deg))
        })
        .unwrap();
    for neighbor in [
        best.checked_sub(1),
        (best + 1 < caps.len()).then_some(best + 1),
    ]
    .into_iter()
    .flatten()
    {
        trials.push(screen((caps[best] + caps[neighbor]) / 2.));
    }
    trials.sort_by(|a, b| {
        error(a.screening_p95_deg)
            .total_cmp(&error(b.screening_p95_deg))
            .then(a.native_cap_deg.total_cmp(&b.native_cap_deg))
    });
    for trial in trials.iter_mut().take(2) {
        if trial.screening_p95_deg.is_some() {
            let paths = run(trial.native_cap_deg);
            trial.full_resolution_p95_deg =
                eval::calibration_p95(problems.iter().zip(&paths), shell, true);
        }
    }
    let best = trials
        .iter()
        .take(2)
        .min_by(|a, b| {
            error(a.full_resolution_p95_deg)
                .total_cmp(&error(b.full_resolution_p95_deg))
                .then(a.native_cap_deg.total_cmp(&b.native_cap_deg))
        })
        .unwrap();
    (best.native_cap_deg, trials)
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct Usage {
    kernel_wall_s: f64,
    kernel_cpu_s: Option<f64>,
    worker_peak_rss_bytes: Option<u64>,
}

#[derive(Deserialize, Serialize)]
struct WorkerRecord {
    usage: Usage,
    path: Path,
}

struct Trial {
    levels: Vec<WorkerRecord>,
    timed_out: bool,
    load: Option<[f64; 3]>,
}

#[derive(Serialize)]
struct TrialTime {
    completed_levels: usize,
    kernel_wall_s: f64,
    kernel_cpu_s: Option<f64>,
    worker_peak_rss_bytes: Option<u64>,
    starting_load_1_5_15_min: Option<[f64; 3]>,
    timed_out: bool,
}

#[derive(Serialize)]
struct Timing {
    machine: String,
    shared_region_build_wall_s: f64,
    shared_region_build_cpu_s: Option<f64>,
    trials: Vec<TrialTime>,
    median_wall_s: Option<f64>,
    median_cpu_s: Option<f64>,
    peak_rss_bytes: Option<u64>,
}

#[derive(Serialize)]
struct Topology {
    full_bands: usize,
    polygons: usize,
    cutting_seam_crossings: usize,
    entry_seam_crossings: usize,
    signed_cut_travel_s_mm: f64,
    nearest_cut_centre_to_display_seam_mm: Option<f64>,
}

#[derive(Serialize)]
struct LevelResult {
    name: String,
    level_mm: f64,
    shell_scale: Point,
    status: Option<String>,
    notes: Vec<String>,
    topology: Topology,
    #[serde(skip_serializing_if = "Option::is_none")]
    front_link_postpass: Option<FrontLinkChanges>,
    base: Metrics,
    shell_top: Option<Metrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<Path>,
}

#[derive(Serialize)]
struct ResultData {
    case: String,
    variant: String,
    target_deg: f64,
    native_cap_deg: Option<f64>,
    native_cap_clamped: bool,
    link_policy: &'static str,
    calibration: Vec<CalibrationSample>,
    path_bytes_identical: Option<bool>,
    failures: usize,
    base: Metrics,
    shell_top: Option<Metrics>,
    levels: Vec<LevelResult>,
    timing: Timing,
}

struct PreparedCase {
    problems: Vec<ChartProblem>,
    input_file: PathBuf,
    wall_s: f64,
    cpu_s: Option<f64>,
}

impl PreparedCase {
    fn new(case: &str, out: &FsPath) -> Result<Self, String> {
        let cpu = cpu_seconds();
        let clock = Instant::now();
        let problems = cases::build(case, None)?;
        let wall_s = clock.elapsed().as_secs_f64();
        let cpu_s = cpu_seconds().zip(cpu).map(|(end, start)| end - start);
        let input_file = out.join(format!(".input-{case}-{}", std::process::id()));
        serde_json::to_writer(File::create(&input_file).map_err(err)?, &problems).map_err(err)?;
        Ok(Self {
            problems,
            input_file,
            wall_s,
            cpu_s,
        })
    }
}

impl Drop for PreparedCase {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.input_file);
    }
}

fn configure(problems: &mut [ChartProblem], variant: &Variant) {
    for p in problems {
        if let Some(target) = variant.target {
            p.target_deg = target;
        }
        if variant.metric {
            p.metric = Some(Metric::Constant(p.shell_scale));
        }
    }
}

fn cpu_seconds() -> Option<f64> {
    let u = getrusage(UsageWho::RUSAGE_SELF).ok()?;
    Some((u.user_time().num_microseconds() + u.system_time().num_microseconds()) as f64 / 1e6)
}

fn peak_rss_bytes() -> Option<u64> {
    let u = getrusage(UsageWho::RUSAGE_SELF).ok()?;
    let unit = if cfg!(target_os = "macos") { 1 } else { 1024 };
    u64::try_from(u.max_rss()).ok().map(|n| n * unit)
}

fn machine() -> String {
    let model = Command::new("sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()
        .and_then(|o| {
            o.status
                .success()
                .then(|| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        })
        .or_else(|| {
            let out = Command::new("system_profiler")
                .arg("SPHardwareDataType")
                .output()
                .ok()?;
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .find_map(|line| line.trim().strip_prefix("Chip: ").map(str::to_owned))
        })
        .unwrap_or_else(|| std::env::consts::ARCH.into());
    let cores = std::thread::available_parallelism().map_or(0, usize::from);
    format!("{model}, {cores} logical CPUs, {}", std::env::consts::OS)
}

fn load_average() -> Option<[f64; 3]> {
    let out = Command::new("uptime").output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    let fields = s.rsplit_once("load average")?.1.split_once(':')?.1;
    fields
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|s| s.parse::<f64>().ok())
        .collect::<Vec<_>>()
        .try_into()
        .ok()
}

fn worker(input_file: &str, variant: &Variant) -> Result<(), String> {
    let input = BufReader::new(File::open(input_file).map_err(err)?);
    let mut problems: Vec<ChartProblem> = serde_json::from_reader(input).map_err(err)?;
    configure(&mut problems, variant);
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for p in &problems {
        let cpu = cpu_seconds();
        let start = Instant::now();
        let path = variant.plan(p);
        let wall = start.elapsed().as_secs_f64();
        let usage = Usage {
            kernel_wall_s: wall,
            kernel_cpu_s: cpu_seconds().zip(cpu).map(|(end, start)| end - start),
            worker_peak_rss_bytes: peak_rss_bytes(),
        };
        serde_json::to_writer(&mut out, &WorkerRecord { usage, path }).map_err(err)?;
        writeln!(out).map_err(err)?;
        out.flush().map_err(err)?;
    }
    Ok(())
}

fn trial(
    case: &str,
    variant: &Variant,
    scratch: &FsPath,
    input: &FsPath,
    timeout: Duration,
) -> Result<Trial, String> {
    let out = File::create(scratch).map_err(err)?;
    let mut command = Command::new(std::env::current_exe().map_err(err)?);
    command.args(["_worker", &variant.label()]).arg(input);
    if let Some(cap) = variant.calibrated_native_cap {
        command.arg(cap.to_string());
    }
    command.stdout(Stdio::from(out));
    let load = load_average();
    let mut child = command.spawn().map_err(err)?;
    let start = Instant::now();
    let mut timed_out = false;
    loop {
        if let Some(status) = child.try_wait().map_err(err)? {
            if !status.success() {
                eprintln!("{case}/{} worker {status}", variant.label());
            }
            break;
        }
        if start.elapsed() >= timeout {
            timed_out = true;
            // The worker may reach completion between try_wait and kill.
            let _ = child.kill();
            child.wait().map_err(err)?;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut levels = Vec::new();
    for line in BufReader::new(File::open(scratch).map_err(err)?).lines() {
        let line = line.map_err(err)?;
        match serde_json::from_str(&line) {
            Ok(record) => levels.push(record),
            Err(_) if timed_out => break,
            Err(e) => return Err(format!("worker output {case}/{}: {e}", variant.label())),
        }
    }
    Ok(Trial {
        levels,
        timed_out,
        load,
    })
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let i = values.len() / 2;
    values.get(i).map(|value| {
        if values.len() % 2 == 0 {
            (value + values[i - 1]) / 2.
        } else {
            *value
        }
    })
}

fn timing(trials: &[Trial], prepared: &PreparedCase, machine: &str) -> Timing {
    let level_count = prepared.problems.len();
    let rows: Vec<_> = trials
        .iter()
        .map(|trial| TrialTime {
            completed_levels: trial.levels.len(),
            kernel_wall_s: trial
                .levels
                .iter()
                .map(|level| level.usage.kernel_wall_s)
                .sum(),
            kernel_cpu_s: trial
                .levels
                .iter()
                .map(|level| level.usage.kernel_cpu_s)
                .sum(),
            worker_peak_rss_bytes: trial
                .levels
                .iter()
                .filter_map(|level| level.usage.worker_peak_rss_bytes)
                .max(),
            starting_load_1_5_15_min: trial.load,
            timed_out: trial.timed_out,
        })
        .collect();
    let completed = || {
        rows.iter()
            .filter(|row| !row.timed_out && row.completed_levels == level_count)
    };
    Timing {
        machine: machine.to_owned(),
        shared_region_build_wall_s: prepared.wall_s,
        shared_region_build_cpu_s: prepared.cpu_s,
        median_wall_s: median(completed().map(|row| row.kernel_wall_s).collect()),
        median_cpu_s: median(completed().filter_map(|row| row.kernel_cpu_s).collect()),
        peak_rss_bytes: rows
            .iter()
            .filter_map(|row| row.worker_peak_rss_bytes)
            .max(),
        trials: rows,
    }
}

fn topology(p: &ChartProblem, path: &Path) -> Topology {
    let mut result = Topology {
        full_bands: p.region.bands.len(),
        polygons: p.region.polygons.len(),
        cutting_seam_crossings: 0,
        entry_seam_crossings: 0,
        signed_cut_travel_s_mm: 0.,
        nearest_cut_centre_to_display_seam_mm: None,
    };
    if let (Domain::Periodic { period }, Some(mut prev)) = (p.domain, path.start) {
        for m in &path.moves {
            let crossings = (((m.to[1] - p.chart_origin) / period).floor()
                - ((prev[1] - p.chart_origin) / period).floor())
            .abs() as usize;
            if m.kind == Kind::Cut {
                result.cutting_seam_crossings += crossings;
                result.signed_cut_travel_s_mm += m.to[1] - prev[1];
                let distance = |q: Point| {
                    let s = (q[1] - p.chart_origin).rem_euclid(period);
                    s.min(period - s)
                };
                let nearest = if crossings > 0 {
                    0.
                } else {
                    distance(prev).min(distance(m.to))
                };
                result.nearest_cut_centre_to_display_seam_mm = Some(
                    result
                        .nearest_cut_centre_to_display_seam_mm
                        .map_or(nearest, |v| v.min(nearest)),
                );
            } else if m.kind == Kind::Entry {
                result.entry_seam_crossings += crossings;
            }
            prev = m.to;
        }
    }
    result
}

#[derive(Default, Serialize)]
struct FrontLinkChanges {
    replaced_runs: usize,
    removed_planar_link_mm: f64,
    added_planar_lift_mm: f64,
    excluded_contact_runs: usize,
    local_model_saved_s: f64,
}

/// The complete chart replay identifies native Link runs that removed stock.
/// Only replace an isolated, zero-removal run in every applicable replay.
fn reprice_front_links(
    p: &ChartProblem,
    path: &mut Path,
    base_contact: &[bool],
    top_contact: Option<&[bool]>,
) -> FrontLinkChanges {
    let Some(mut previous) = path.start else {
        return FrontLinkChanges::default();
    };
    let mut replacements = Vec::new();
    let mut stats = FrontLinkChanges::default();
    for (lo, moves) in indexed_runs(&path.moves) {
        let end = moves.last().unwrap().to;
        if moves[0].kind == Kind::Link {
            let route: Vec<_> = moves.iter().map(|m| m.to).collect();
            let displacement = p.domain.delta(previous, end);
            let stay = motion_time::link_seconds(previous, &route);
            let lift = motion_time::lift_seconds(displacement);
            if stay > lift {
                let touches = |flags: &[bool]| flags[lo..lo + moves.len()].iter().any(|&v| v);
                if touches(base_contact) || top_contact.is_some_and(touches) {
                    stats.excluded_contact_runs += 1;
                } else {
                    replacements.push(lo..lo + moves.len());
                    stats.replaced_runs += 1;
                    stats.local_model_saved_s += stay - lift;
                    stats.added_planar_lift_mm += displacement[0].hypot(displacement[1]);
                    stats.removed_planar_link_mm += std::iter::once(previous)
                        .chain(route.iter().copied())
                        .zip(route.iter().copied())
                        .map(|(a, b)| (b[0] - a[0]).hypot(b[1] - a[1]))
                        .sum::<f64>();
                }
            }
        }
        previous = end;
    }
    if replacements.is_empty() {
        return stats;
    }
    let old = std::mem::take(&mut path.moves);
    let mut new_index = 0;
    let shift_events = |from: usize, to: usize, removed_count: usize, events: &mut [usize]| {
        for event in events.iter_mut() {
            if *event >= from && *event < to {
                *event -= removed_count;
            }
        }
    };
    // Entry and cut run starts never lie inside a replaced link.
    let mut entry_indices: Vec<_> = path.entries.iter().map(|e| e.first_move).collect();
    let mut cut_indices: Vec<_> = path.cut_runs.iter().map(|e| e.first_move).collect();
    let mut moves = Vec::with_capacity(old.len());
    for range in replacements {
        let removed = new_index - moves.len();
        shift_events(new_index, range.start, removed, &mut entry_indices);
        shift_events(new_index, range.start, removed, &mut cut_indices);
        moves.extend_from_slice(&old[new_index..range.start]);
        moves.push(Move {
            to: old[range.end - 1].to,
            kind: Kind::Lift,
        });
        new_index = range.end;
    }
    let removed = new_index - moves.len();
    shift_events(new_index, old.len(), removed, &mut entry_indices);
    shift_events(new_index, old.len(), removed, &mut cut_indices);
    moves.extend_from_slice(&old[new_index..]);
    for (e, index) in path.entries.iter_mut().zip(entry_indices) {
        e.first_move = index;
    }
    for (e, index) in path.cut_runs.iter_mut().zip(cut_indices) {
        e.first_move = index;
    }
    path.moves = moves;
    stats
}

fn indexed_runs(moves: &[Move]) -> impl Iterator<Item = (usize, &[Move])> {
    let mut start = 0;
    moves.chunk_by(|a, b| a.kind == b.kind).map(move |run| {
        let offset = start;
        start += run.len();
        (offset, run)
    })
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn measure(
    case: &str,
    variant: &Variant,
    out: &FsPath,
    repeats: usize,
    timeout: Duration,
    machine: &str,
    prepared: &PreparedCase,
) -> Result<ResultData, String> {
    let mut problems = prepared.problems.clone();
    configure(&mut problems, variant);
    let label = variant.label();
    eprintln!("{case}/{label} ({repeats} runs)");
    let mut variant = variant.clone();
    let calibration = if let Kernel::Front {
        stock,
        mode: FrontMode::Calibrated,
    } = variant.kernel
        && variant.calibrated_native_cap.is_none()
    {
        let (cap, trials) = calibration(&problems, stock);
        eprintln!("{case}/{label} selected native cap {cap}°");
        variant.calibrated_native_cap = Some(cap);
        trials
    } else {
        Vec::new()
    };
    let scratch = out.join(format!(".trial-{}", std::process::id()));
    let mut trials = Vec::new();
    for _ in 0..repeats {
        trials.push(trial(
            case,
            &variant,
            &scratch,
            &prepared.input_file,
            timeout,
        )?);
    }
    fs::remove_file(scratch).map_err(err)?;
    let times = timing(&trials, prepared, machine);
    let complete: Vec<_> = trials
        .iter()
        .filter(|trial| !trial.timed_out && trial.levels.len() == problems.len())
        .collect();
    let identical = if complete.len() >= 2 {
        let signature = |trial: &Trial| {
            serde_json::to_vec(&trial.levels.iter().map(|r| &r.path).collect::<Vec<_>>())
        };
        let first = signature(complete[0]).map_err(err)?;
        Some(
            complete[1..]
                .iter()
                .all(|r| signature(r).is_ok_and(|s| s == first)),
        )
    } else {
        None
    };
    let trial = complete
        .first()
        .copied()
        .or_else(|| trials.iter().max_by_key(|t| t.levels.len()))
        .ok_or("no benchmark trials")?;
    let mut rows = Vec::new();
    let mut base_results: Vec<Evaluation> = Vec::new();
    let mut shell_results: Vec<Evaluation> = Vec::new();
    let is_periodic = matches!(problems[0].domain, Domain::Periodic { .. });
    for (i, p) in problems.iter().enumerate() {
        let mut path = trial.levels.get(i).map_or_else(
            || Path {
                failure: Some(if trial.timed_out {
                    format!(
                        "worker exceeded {} s case timeout before this level returned",
                        timeout.as_secs()
                    )
                } else {
                    "worker exited before emitting this level".into()
                }),
                ..Path::default()
            },
            |r| r.path.clone(),
        );
        let mut base = eval::evaluate(p, &path, false);
        let mut shell = is_periodic.then(|| eval::evaluate(p, &path, true));
        let front_link_postpass = if matches!(variant.kernel, Kernel::Front { .. }) {
            let stats = reprice_front_links(
                p,
                &mut path,
                &base.link_removed_by_move,
                shell.as_ref().map(|e| e.link_removed_by_move.as_slice()),
            );
            if stats.replaced_runs > 0 {
                base = eval::evaluate(p, &path, false);
                shell = is_periodic.then(|| eval::evaluate(p, &path, true));
            }
            Some(stats)
        } else {
            None
        };
        let mut failures = Vec::new();
        if base.metrics.max_outside_allowed_mm > 0. {
            failures.push(format!(
                "Outside-allowed cut gate: {:.5} mm of cut, {:.8} mm maximum excursion",
                base.metrics.outside_allowed_mm, base.metrics.max_outside_allowed_mm,
            ));
        }
        if matches!(variant.kernel, Kernel::Raster { .. }) {
            if base.metrics.radius_violation.total_mm > 0. {
                let violation = &base.metrics.radius_violation;
                failures.push(format!(
                    "R/2 radius gate: {:.3} mm steering, {:.3} mm pass joins, {:.3} mm recovery",
                    violation.steering_mm, violation.pass_joins_mm, violation.recovery_mm,
                ));
            }
            let primary = if variant.metric {
                shell.as_ref().unwrap_or(&base)
            } else {
                &base
            };
            if primary.metrics.reachable_leftover_mm2 > primary.metrics.replay_cell_mm2 * 0.5 {
                failures.push(format!(
                    "Independent replay found {:.4} mm² reachable leftover ({} remnants)",
                    primary.metrics.reachable_leftover_mm2, primary.metrics.reachable_remnants,
                ));
            }
            for (name, replay) in
                std::iter::once(("base", &base)).chain(shell.as_ref().map(|v| ("top", v)))
            {
                if replay.metrics.link_removed_mm2 > replay.metrics.replay_cell_mm2 * 0.5 {
                    failures.push(format!(
                        "{name} links removed {:.4} mm²",
                        replay.metrics.link_removed_mm2
                    ));
                }
            }
        }
        if !failures.is_empty() {
            if let Some(previous) = path.failure.take() {
                failures.insert(0, previous);
            }
            path.failure = Some(failures.join(". "));
        }
        rows.push(LevelResult {
            name: p.name.clone(),
            level_mm: p.level,
            shell_scale: p.shell_scale,
            status: path.failure.clone(),
            notes: path.notes.clone(),
            topology: topology(p, &path),
            front_link_postpass,
            base: base.metrics.clone(),
            shell_top: shell.as_ref().map(|s| s.metrics.clone()),
            path: Some(path),
        });
        base_results.push(base);
        if let Some(shell) = shell {
            shell_results.push(shell);
        }
    }
    let failures = rows.iter().filter(|row| row.status.is_some()).count();
    let data = ResultData {
        case: case.into(),
        variant: label.clone(),
        target_deg: problems[0].target_deg,
        native_cap_deg: variant.native_cap(&problems[0]),
        native_cap_clamped: matches!(
            variant.kernel,
            Kernel::Front {
                mode: FrontMode::Converted | FrontMode::Roughing { .. },
                ..
            }
        ) && 2. * problems[0].target_deg > 170.,
        link_policy: match variant.kernel {
            Kernel::Front { .. } => "economical_replay_screened_postpass",
            Kernel::Raster { .. } if variant.always_stay_down => "always_stay_down",
            Kernel::Raster { .. } => "economical_in_planner",
        },
        calibration,
        path_bytes_identical: identical,
        failures,
        base: eval::combine(&base_results),
        shell_top: is_periodic.then(|| eval::combine(&shell_results)),
        levels: rows,
        timing: times,
    };
    let dir = out.join(case);
    fs::create_dir_all(&dir).map_err(err)?;
    let engagement = if is_periodic {
        &shell_results
    } else {
        &base_results
    };
    let levels = problems
        .iter()
        .zip(&data.levels)
        .zip(engagement)
        .map(|((p, row), e)| (p, row.path.as_ref().unwrap(), e));
    if case != "pocket-coupon-tilted" {
        let plot = output::svg(case, &label, data.target_deg, levels);
        fs::write(dir.join(format!("{label}.svg")), plot).map_err(err)?;
    }
    Ok(data)
}

fn matrix() -> Vec<(&'static str, Variant)> {
    let mut result = Vec::new();
    for &case in cases::CASES {
        let targets: &[Option<f64>] = if case.starts_with("pocket-coupon") {
            &[Some(45.), Some(70.), Some(90.)]
        } else {
            &[None]
        };
        for &target in targets {
            let mut add = |kernel, metric| {
                result.push((
                    case,
                    Variant {
                        kernel,
                        target,
                        metric,
                        calibrated_native_cap: None,
                        always_stay_down: false,
                    },
                ))
            };
            add(Kernel::front(false), false);
            add(Kernel::Raster { resolution: 32 }, false);
            if case == "pocket-coupon-tilted" {
                if target == Some(70.) {
                    add(
                        Kernel::Front {
                            stock: false,
                            mode: FrontMode::Calibrated,
                        },
                        false,
                    );
                }
                continue;
            }
            add(Kernel::front(true), false);
            add(Kernel::Raster { resolution: 16 }, false);
            add(Kernel::Raster { resolution: 64 }, false);
            if case.starts_with("cylinder") {
                add(Kernel::front(false), true);
                add(Kernel::Raster { resolution: 32 }, true);
            }
            if matches!(case, "pocket-coupon" | "mold-levels") {
                for omit_empty in [false, true] {
                    add(
                        Kernel::Front {
                            stock: false,
                            mode: FrontMode::Roughing { omit_empty },
                        },
                        false,
                    );
                }
            }
            add(
                Kernel::Front {
                    stock: false,
                    mode: FrontMode::Calibrated,
                },
                false,
            );
            add(Kernel::unconverted(false), false);
            add(Kernel::unconverted(true), false);
            if (case == "pocket-coupon" && target == Some(45.)) || case == "mold-levels" {
                result.push((
                    case,
                    Variant {
                        kernel: Kernel::Raster { resolution: 32 },
                        target,
                        metric: false,
                        calibrated_native_cap: None,
                        always_stay_down: true,
                    },
                ));
            }
        }
    }
    result
}

fn parse_label(label: &str) -> Result<Variant, String> {
    let metric = label.ends_with("-metric");
    let text = label.strip_suffix("-metric").unwrap_or(label);
    let (text, target) = match text.rsplit_once('-') {
        Some((kernel, angle)) if angle.parse::<f64>().is_ok() => {
            (kernel, angle.parse::<f64>().ok())
        }
        _ => (text, None),
    };
    let always_stay_down = text.ends_with("-always-stay-down");
    let text = text.strip_suffix("-always-stay-down").unwrap_or(text);
    let kernel = match text {
        "raster" | "raster32" => Kernel::Raster { resolution: 32 },
        "raster16" => Kernel::Raster { resolution: 16 },
        "raster64" => Kernel::Raster { resolution: 64 },
        _ => {
            let (stock, suffix) = if let Some(suffix) = text.strip_prefix("stock-front") {
                (true, suffix)
            } else if let Some(suffix) = text.strip_prefix("front") {
                (false, suffix)
            } else {
                return Err(format!("unknown kernel {text}"));
            };
            let mode = match suffix {
                "" => FrontMode::Converted,
                "-unconverted" => FrontMode::Unconverted,
                "-calibrated" => FrontMode::Calibrated,
                "-roughing-keep" => FrontMode::Roughing { omit_empty: false },
                "-roughing-omit" => FrontMode::Roughing { omit_empty: true },
                _ => return Err(format!("unknown front mode {suffix}")),
            };
            Kernel::Front { stock, mode }
        }
    };
    Ok(Variant {
        kernel,
        target,
        metric,
        calibrated_native_cap: None,
        always_stay_down,
    })
}

fn write_json(out: &FsPath, data: &ResultData) -> Result<(), String> {
    let file =
        File::create(out.join(&data.case).join(format!("{}.json", data.variant))).map_err(err)?;
    let mut writer = std::io::BufWriter::new(file);
    // Metrics and paths use full precision and are independent of the timing section.
    serde_json::to_writer(&mut writer, data).map_err(err)?;
    writeln!(writer).map_err(err)?;
    writer.flush().map_err(err)
}

fn axis_roundtrip(path: &Path) -> f64 {
    path.start
        .into_iter()
        .chain(path.moves.iter().map(|m| m.to))
        .map(|q| {
            let (tip, _) = cases::tilted_to_part(q);
            let r = cases::tilted_to_chart(tip);
            (q[0] - r[0]).hypot(q[1] - r[1])
        })
        .fold(0., f64::max)
}

fn metamorphic(results: &[ResultData]) -> String {
    let mut text = String::from(
        "| Tilted variant | Identical generated chart paths | Max chart → part → chart error (mm) |\n|---|---|---:|\n",
    );
    for result in results.iter().filter(|r| r.case == "pocket-coupon-tilted") {
        let reference = results
            .iter()
            .find(|r| r.case == "pocket-coupon" && r.variant == result.variant);
        if let Some(reference) = reference {
            let equal = result
                .levels
                .iter()
                .map(|r| &r.path)
                .eq(reference.levels.iter().map(|r| &r.path));
            let error = result
                .levels
                .iter()
                .filter_map(|r| r.path.as_ref())
                .map(axis_roundtrip)
                .fold(0., f64::max);
            text.push_str(&format!(
                "| {} | {} | {:.2e} |\n",
                result.variant, equal, error
            ));
        }
    }
    text
}

fn execute() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let usage = "usage: s2 run <case> <kernel> [--target DEG] [--metric] [--repeats N] [--timeout S] [--output DIR]\n       s2 all [--repeats N] [--timeout S] [--output DIR]";
    if command == "_worker" {
        let mut variant = parse_label(&args.next().ok_or(usage)?)?;
        let input_file = args.next().ok_or(usage)?;
        variant.calibrated_native_cap = args.next().map(|v| v.parse()).transpose().map_err(err)?;
        return worker(&input_file, &variant);
    }
    let run = match command.as_str() {
        "run" => Some((
            args.next().ok_or(usage)?,
            parse_label(&args.next().ok_or(usage)?)?,
        )),
        "all" => None,
        "-h" | "--help" | "" => {
            println!("{usage}");
            return Ok(());
        }
        _ => return Err(usage.into()),
    };
    let mut timeout = DEFAULT_TIMEOUT_S;
    let mut repeats = 3;
    let mut target = None;
    let mut metric = false;
    let mut out = PathBuf::from("results");
    while let Some(option) = args.next() {
        match option.as_str() {
            "--target" => target = Some(args.next().ok_or(usage)?.parse::<f64>().map_err(err)?),
            "--metric" => metric = true,
            "--timeout" => timeout = args.next().ok_or(usage)?.parse().map_err(err)?,
            "--repeats" => repeats = args.next().ok_or(usage)?.parse().map_err(err)?,
            "--output" => out = PathBuf::from(args.next().ok_or(usage)?),
            _ => return Err(format!("unknown option {option}\n{usage}")),
        }
    }
    if repeats == 0 || timeout == 0 || target.is_some_and(|v| !v.is_finite() || v <= 0. || v > 170.)
    {
        return Err("repeats and timeout must be positive and target must be in (0, 170]".into());
    }
    fs::create_dir_all(&out).map_err(err)?;
    let machine = machine();
    let timeout = Duration::from_secs(timeout);
    if let Some((case, mut variant)) = run {
        variant.target = target.or(variant.target);
        variant.metric |= metric;
        let prepared = PreparedCase::new(&case, &out)?;
        let result = measure(&case, &variant, &out, repeats, timeout, &machine, &prepared)?;
        write_json(&out, &result)?;
        print!("{}", output::tables(std::slice::from_ref(&result)));
        return Ok(());
    }
    if target.is_some() || metric {
        return Err("--target and --metric apply to run only".into());
    }
    let mut results: Vec<ResultData> = Vec::new();
    let mut prepared = None;
    for (case, mut variant) in matrix() {
        if case == "pocket-coupon-tilted"
            && matches!(
                variant.kernel,
                Kernel::Front {
                    mode: FrontMode::Calibrated,
                    ..
                }
            )
        {
            variant.calibrated_native_cap = results
                .iter()
                .find(|row| row.case == "pocket-coupon" && row.variant == variant.label())
                .and_then(|row| row.native_cap_deg);
        }
        if prepared.as_ref().is_none_or(|(last, _)| case != *last) {
            prepared = Some((case, PreparedCase::new(case, &out)?));
        }
        let (_, prepared) = prepared.as_ref().unwrap();
        let mut result = measure(case, &variant, &out, repeats, timeout, &machine, prepared)?;
        let keep_for_tilt = case.starts_with("pocket-coupon")
            && matches!(
                variant.kernel,
                Kernel::Front {
                    stock: false,
                    mode: FrontMode::Converted | FrontMode::Calibrated
                } | Kernel::Raster { resolution: 32 }
            );
        let paths = result
            .levels
            .iter_mut()
            .map(|r| r.path.take())
            .collect::<Vec<_>>();
        write_json(&out, &result)?;
        if keep_for_tilt {
            for (level, path) in result.levels.iter_mut().zip(paths) {
                level.path = path;
            }
        }
        results.push(result);
    }
    let periodic_checks = periodic::run_checks()?;
    let summary = format!(
        "# S2 measurements\n\n{}\n## Tilted plane check\n\n{}\n## Fixed-chart periodic checks\n\n{}",
        output::tables(&results),
        metamorphic(&results),
        periodic::table(&periodic_checks),
    );
    fs::write(out.join("summary.md"), summary).map_err(err)?;
    for row in results.iter().filter(|r| r.case == "pocket-coupon-tilted") {
        let previous = out.join(&row.case).join(format!("{}.svg", row.variant));
        if previous.exists() {
            fs::remove_file(previous).map_err(err)?;
        }
    }
    let mut bytes = fs::metadata(out.join("summary.md")).map_err(err)?.len();
    for row in &results {
        let stem = out.join(&row.case).join(&row.variant);
        bytes += fs::metadata(stem.with_extension("json"))
            .map_err(err)?
            .len();
        if row.case != "pocket-coupon-tilted" {
            bytes += fs::metadata(stem.with_extension("svg")).map_err(err)?.len();
        }
    }
    if bytes > OUTPUT_LIMIT {
        return Err(format!("compact matrix exceeds 5 MiB ({bytes} bytes)"));
    }
    eprintln!("matrix retained {bytes} bytes (geometry paths available via run)");
    println!("wrote {}", out.join("summary.md").display());
    Ok(())
}

fn main() {
    if let Err(e) = execute() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use problem::{CutPhase, CutRun, CuttingSense, EntryEvent, EntryKind, Region};

    #[test]
    fn front_repricing_preserves_stock_contact_and_remaps_events() {
        let p = cases::build("pocket-coupon", None).unwrap().remove(0);
        let fixture = Path {
            start: Some([0., 0.]),
            moves: vec![
                Move {
                    to: [30., 0.],
                    kind: Kind::Link,
                },
                Move {
                    to: [0., 0.],
                    kind: Kind::Link,
                },
                Move {
                    to: [0., 0.],
                    kind: Kind::Entry,
                },
                Move {
                    to: [1., 0.],
                    kind: Kind::Cut,
                },
            ],
            entries: vec![EntryEvent {
                first_move: 2,
                kind: EntryKind::Plunge,
            }],
            cut_runs: vec![CutRun {
                first_move: 3,
                phase: CutPhase::Main,
            }],
            ..Path::default()
        };
        let clear = [false; 4];
        let mut touched = fixture.clone();
        let top = [false, true, false, false];
        let kept = reprice_front_links(&p, &mut touched, &clear, Some(&top));
        assert_eq!(kept.excluded_contact_runs, 1);
        assert_eq!(touched, fixture);
        let replaced = reprice_front_links(&p, &mut touched, &clear, None);
        assert_eq!(replaced.replaced_runs, 1);
        assert_eq!(touched.moves[0].kind, Kind::Lift);
        assert_eq!(touched.moves[0].to, [0., 0.]);
        assert_eq!(touched.entries[0].first_move, 1);
        assert_eq!(touched.cut_runs[0].first_move, 2);
    }

    #[test]
    fn local_metric_is_supported_by_the_raster_but_needs_a_new_front_proof() {
        let mut p = cases::build("cylinder-band", None).unwrap().remove(0);
        p.region.bands[0][1] = 16.;
        p.initial_material = p.region.clone();
        p.metric = Some(Metric::Local(|q| [1., 1.1 + 0.03 * (q[1] / 19.).cos()]));
        let path = kernel_raster::run(&p, 32).unwrap();
        assert!(path.failure.is_none());
        assert!(path.moves.iter().any(|m| m.kind == Kind::Cut));
        assert!(
            path.moves
                .iter()
                .filter(|m| m.kind == Kind::Cut)
                .all(|m| p.allowed(m.to))
        );
        let failure = kernel_front::run(&p, false).unwrap_err();
        assert!(failure.contains("position-varying footprint"));
    }

    #[test]
    fn arbitrary_chart_origin_shift_preserves_full_band_path_and_replay() {
        let period = 2. * std::f64::consts::PI * 9.;
        let region = Region {
            polygons: vec![],
            bands: vec![[0., 20.]],
        };
        let mut p = ChartProblem {
            name: "periodic shift oracle".into(),
            level: 9.,
            stepdown_mm: 2.,
            domain: Domain::Periodic { period },
            region: region.clone(),
            initial_material: region,
            tool_radius: 4.,
            target_deg: 60.,
            cutting_sense: CuttingSense::Climb,
            min_cut_radius: 2.,
            metric: Some(Metric::Constant([1., 11. / 9.])),
            open_entry: None,
            entry_anchor: None,
            chart_origin: 0.,
            shell_scale: [1., 11. / 9.],
        };
        let first = kernel_raster::run(&p, 32).unwrap();
        let baseline = eval::evaluate(&p, &first, true).metrics;
        assert!(baseline.cut_mm > period);
        assert!(topology(&p, &first).cutting_seam_crossings > 0);
        for origin in [period * 0.197_393, -period * 1.467_19] {
            p.chart_origin = origin;
            let shifted = kernel_raster::run(&p, 32).unwrap();
            assert_eq!(first.moves.len(), shifted.moves.len());
            let pairs = first.start.into_iter().zip(shifted.start).chain(
                first.moves.iter().zip(&shifted.moves).map(|(a, b)| {
                    assert_eq!(a.kind, b.kind);
                    (a.to, b.to)
                }),
            );
            for (a, b) in pairs {
                assert!((a[0] - b[0]).abs() < 1e-8 && (a[1] + origin - b[1]).abs() < 1e-8);
            }
            let other = eval::evaluate(&p, &shifted, true).metrics;
            assert_eq!(baseline.point_count, other.point_count);
            assert_eq!(baseline.remnants, other.remnants);
            assert!((baseline.cut_mm - other.cut_mm).abs() < 1e-8);
            assert!((baseline.leftover_mm2 - other.leftover_mm2).abs() < 1e-8);
            assert_eq!(baseline.engagement_p95_deg, other.engagement_p95_deg);
            assert!(
                (baseline.over_target_fraction.unwrap() - other.over_target_fraction.unwrap())
                    .abs()
                    < 1e-8
            );
        }
    }
}
