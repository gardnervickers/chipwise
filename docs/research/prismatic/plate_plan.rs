//! A single-setup plate study using the public Chipwise library.
//!
//! Copy to crates/chipwise/examples/ in a scratch checkout and run
//! cargo run --locked --profile quick -p chipwise --example plate_plan --
//! followed by the STEP path, recipe JSON (or "inventory"), and output directory.
//! Set CW_PLATE_EXPORT=1 to export decoded paths and exact replay ray intervals.

use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    error::Error,
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
    time::Instant,
};

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, PostRequest, SimControl, Simulation,
    frame::{Frame, setup_frame},
    job::{OperationTargets, Origin, OriginZ, Setup, Stock, StockAccuracy, Workholding},
};
use chipwise_dexel::stock::{UNCUT, axes};
use chipwise_sim::motion::Sample;
use serde::Deserialize;
use serde_json::{Map, Value, json};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
struct Recipe {
    operations: Vec<Operation>,
    replay_pitch_mm: Option<f64>,
    vise_gap_mm: Option<f64>,
    path_mode: Option<chipwise_post::PathMode>,
}

#[derive(Deserialize)]
struct Operation {
    name: String,
    kind: String,
    #[serde(default)]
    faces: Vec<usize>,
    #[serde(default)]
    chain_faces: Vec<[usize; 2]>,
    #[serde(default)]
    features: Vec<String>,
    settings: Map<String, Value>,
}

fn save_json(directory: &Path, name: &str, data: &impl serde::Serialize) -> Result<()> {
    let mut writer = BufWriter::new(File::create(directory.join(name))?);
    serde_json::to_writer_pretty(&mut writer, data)?;
    writeln!(writer)?;
    writer.flush()?;
    Ok(())
}

fn author(part: &Part, step: &Path, recipe: Recipe) -> Result<Job> {
    let mut job = Job {
        machine: "xyz".into(),
        setups: vec![Setup {
            id: "top".into(),
            suggest: false,
            three_axis: true,
            origin: Origin {
                z: OriginZ::Custom,
                custom: Some([0.; 3]),
                ..Origin::default()
            },
            ..Setup::default()
        }],
        stock: Stock::grown([0.; 3], [0., 0., 1.]),
        workholding: Some(Workholding::None),
        ..Job::default()
    };
    job.step.filename = step
        .file_name()
        .ok_or("STEP filename missing")?
        .to_string_lossy()
        .into();
    job.step.sha256 = part.sha256().into();
    job.prefs.keep_operation_order = true;
    job.post_options.path_mode = recipe.path_mode.unwrap_or(chipwise_post::PathMode::Exact);
    if let Some(gap) = recipe.vise_gap_mm {
        job.workholding = Some(Workholding::Vise);
        job.setups[0].vise = Some(serde_json::from_value(json!({
            "gripDepth": 3.,
            "underStockClearance": gap,
            "parallels": true,
            "jawWidth": 94.,
            "axis": "X",
        }))?);
    }
    if let Some(pitch) = recipe.replay_pitch_mm {
        job.stock_accuracy = StockAccuracy::Custom(pitch);
    }
    let mut previous = None;
    for (index, operation) in recipe.operations.into_iter().enumerate() {
        let faces = operation
            .faces
            .into_iter()
            .map(|id| {
                part.face_reference(id)
                    .ok_or_else(|| format!("Missing face {id}"))
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let chains = operation
            .chain_faces
            .into_iter()
            .map(|[face, i]| {
                part.inner()
                    .face_chains(face)?
                    .into_iter()
                    .nth(i)
                    .ok_or_else(|| format!("Missing chain {i} of face {face}"))
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let id = job.add_operation(
            &operation.kind,
            "top",
            OperationTargets {
                face_references: faces,
                chains,
                features: operation.features,
                ..OperationTargets::default()
            },
            previous.as_deref(),
            operation.settings,
        )?;
        let authored = job
            .operations
            .iter_mut()
            .find(|op| op.id == id)
            .ok_or("New operation is missing from the job")?;
        let digest = part.sha256();
        authored.id = format!(
            "{}-{}-4{}-8{}-{}{:04x}",
            &digest[..8],
            &digest[8..12],
            &digest[12..15],
            &digest[15..18],
            &digest[18..26],
            index + 1
        );
        authored.name = operation.name;
        previous = Some(authored.id.clone());
    }
    Ok(job)
}

#[derive(Default)]
struct MotionMetrics {
    moves: usize,
    feed_s: f64,
    noncut_s: f64,
    cut_mm: f64,
    removed_mm3: f64,
}

fn motion_metrics(
    simulation: &Simulation,
    frame: Frame,
    mut csv: Option<&mut dyn Write>,
) -> Result<BTreeMap<String, MotionMetrics>> {
    let replay = simulation.replay();
    let motion = simulation.motion();
    if let Some(writer) = &mut csv {
        writeln!(
            writer,
            "operation,kind,line,tool,t0,t1,x0,y0,z0,x1,y1,z1,motion"
        )?;
    }
    let volumes = simulation.stock().removed_volume_by_line();
    let mut counted = BTreeSet::new();
    let mut metrics = BTreeMap::<String, MotionMetrics>::new();
    for movement in &motion.moves {
        let op = movement
            .op
            .and_then(|i| replay.ops.get(i))
            .map_or("", String::as_str);
        let tool = movement
            .tool
            .map(|i| motion.tools[i].to_string())
            .unwrap_or_default();
        let kind = movement.semantic.map_or_else(
            || format!("{:?}", movement.kind),
            |semantic| format!("{semantic:?}"),
        );
        let duration = movement.t1 - movement.t0;
        let entry = metrics.entry(op.to_owned()).or_default();
        entry.moves += 1;
        if movement.is_non_cutting() {
            entry.noncut_s += duration;
        } else {
            entry.feed_s += duration;
        }
        if counted.insert(movement.line) {
            entry.removed_mm3 += volumes.get(&movement.line).copied().unwrap_or_default();
        }
        let machine = replay.machine.as_ref();
        let samples = if movement.is_constant_axis_linear() {
            [0., 1.]
                .map(|f| Sample {
                    f,
                    time: movement.time_at(f),
                    pose: movement.pose(machine, f),
                })
                .to_vec()
        } else {
            movement.samples_with_chord_tolerance(machine, 0.5, 0.005)?
        };
        for pair in samples.windows(2) {
            let [x0, y0, z0] = frame.model(pair[0].pose.tip);
            let [x1, y1, z1] = frame.model(pair[1].pose.tip);
            let segment_mm = (x1 - x0).hypot(y1 - y0).hypot(z1 - z0);
            if !movement.is_non_cutting() {
                entry.cut_mm += segment_mm;
            }
            if let Some(writer) = &mut csv {
                let t0 = pair[0].time;
                let t1 = pair[1].time;
                writeln!(
                    writer,
                    "{op},{kind},{},{tool},{t0},{t1},{x0},{y0},{z0},{x1},{y1},{z1},{:?}",
                    movement.line, movement.kind
                )?;
            }
        }
    }
    Ok(metrics)
}

fn export_stock(simulation: &Simulation, frame: Frame, directory: &Path) -> Result<()> {
    let stock = simulation.stock();
    let grid = stock.grid();
    save_json(
        directory,
        "stock-grid.json",
        &json!({
            "min": grid.min, "max": grid.max, "pitch": grid.pitch, "dims": grid.dims,
            "model_origin": frame.origin, "model_to_work_rows": frame.rows,
            "transverse_axes": [axes(0), axes(1), axes(2)],
        }),
    )?;
    let mut writer = BufWriter::new(File::create(directory.join("stock-runs.csv"))?);
    writeln!(writer, "axis,i,j,low,high")?;
    for axis in 0..3 {
        let (u, v) = axes(axis);
        for j in 0..grid.dims[v] {
            for i in 0..grid.dims[u] {
                for run in stock
                    .runs(axis, i + grid.dims[u] * j)
                    .filter(|run| run.source == UNCUT)
                {
                    writeln!(
                        writer,
                        "{axis},{i},{j},{},{}",
                        run.range.low, run.range.high
                    )?;
                }
            }
        }
    }
    writer.flush()?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [step, recipe, directory] = args.as_slice() else {
        return Err("Usage: plate_plan STEP RECIPE_JSON_OR_INVENTORY OUTPUT_DIR".into());
    };
    let (step, directory) = (Path::new(step), Path::new(directory));
    fs::create_dir_all(directory)?;
    let part = Part::from_step(&fs::read(step)?)?;
    if recipe == "inventory" {
        save_json(directory, "inventory.json", &part.inner().analysis)?;
        return Ok(());
    }
    let job = author(&part, step, serde_json::from_slice(&fs::read(recipe)?)?)?;
    save_json(directory, "plate.job.json", &job)?;
    let document = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let start = Instant::now();
    let plan = engine.plan(&document, &PlanControl::default())?;
    let plan_s = start.elapsed().as_secs_f64();
    let planning: Vec<_> = plan
        .planning_findings()
        .chain(plan.retained_contacts())
        .collect();
    let pass_omissions: BTreeMap<_, _> = plan
        .planned()
        .programs
        .iter()
        .flat_map(|program| program.omitted.iter())
        .collect();
    let outcomes = &plan.planned().operation_outcomes;
    let mut operations: Vec<_> = plan.job().operations.iter().map(|op| json!({
        "id": op.id, "name": op.name, "kind": op.kind, "status": op.status, "reason": op.reason,
        "readouts": op.readouts, "params": op.params, "geometry": op.geometry,
        "planned_cut_mm": plan.toolpaths("top").iter().find(|path| path.op.0 == op.id)
            .map(|path| path.cutting_length()),
    })).collect();
    save_json(
        directory,
        "planning.json",
        &json!({
            "operations": operations, "findings": planning,
            "pass_omissions": pass_omissions, "operation_outcomes": outcomes,
        }),
    )?;
    eprintln!("Planning finished in {plan_s:.2} s");
    if env::var_os("CW_PLATE_PLAN_ONLY").is_some() {
        return Ok(());
    }
    let start = Instant::now();
    let verified = engine.verify(&document, &plan, &SimControl::default())?;
    let verify_s = start.elapsed().as_secs_f64();
    let start = Instant::now();
    let posted = engine.evaluate_post(&document, &plan, &verified, &PostRequest::default())?;
    let post_s = start.elapsed().as_secs_f64();
    let [simulation] = verified.setups() else {
        return Err("Expected verification of exactly one setup".into());
    };
    let frame = setup_frame(plan.planned(), Some(simulation.setup()))?;
    let export = env::var_os("CW_PLATE_EXPORT").is_some();
    let mut csv = export
        .then(|| File::create(directory.join("motion.csv")))
        .transpose()?
        .map(BufWriter::new);
    let motion = motion_metrics(simulation, frame, csv.as_mut().map(|w| w as &mut dyn Write))?;
    if let Some(csv) = &mut csv {
        csv.flush()?;
    }
    for op in &mut operations {
        let id = op["id"].as_str().unwrap();
        if let Some(stats) = motion.get(id) {
            op["motion"] = json!({
                "moves": stats.moves, "feed_s": stats.feed_s, "noncut_s": stats.noncut_s,
                "cut_mm": stats.cut_mm, "removed_mm3": stats.removed_mm3,
                "machine_s": simulation.replay().machine_ops.get(id),
            });
        }
    }
    for program in &posted.files {
        fs::write(directory.join(&program.name), &program.text)?;
    }
    let stock = simulation.stock();
    let findings: Vec<_> = verified.findings().collect();
    let omitted: Vec<_> = document
        .job()
        .operations
        .iter()
        .filter(|op| !simulation.replay().ops.contains(&op.id))
        .map(|op| &op.id)
        .collect();
    save_json(
        directory,
        "summary.json",
        &json!({
        "operations": operations, "omitted": omitted, "pass_omissions": pass_omissions,
        "operation_outcomes": outcomes, "plan_s": plan_s, "verify_s": verify_s,
            "post_s": post_s, "motion_s": simulation.motion().total,
            "machine_s": simulation.replay().machine_total, "posted_replay": simulation.posted(),
            "stock_chain_complete": simulation.stock_chain_complete(), "stock": stock.summary,
            "stock_pitch_mm": stock.grid().pitch, "regions": stock.regions, "findings": findings,
            "release": posted.decisions, "files": posted.files.iter().map(|f| &f.name).collect::<Vec<_>>(),
        }),
    )?;
    if export {
        export_stock(simulation, frame, directory)?;
    }
    if posted.files.len() != 1
        || !omitted.is_empty()
        || !simulation.posted()
        || !simulation.stock_chain_complete()
        || stock.summary.collisions != 0
    {
        return Err("Plate program did not satisfy release, omission, or collision checks; see summary.json".into());
    }
    Ok(())
}
