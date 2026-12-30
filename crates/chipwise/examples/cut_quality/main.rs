//! Offline review of posted toolpath motion. See README.md.
use chipwise::{
    Document, Engine, EngineOptions, Part, PlanControl, PostRequest, SimControl, config::read_draft,
};
use chipwise::{
    config::{OptionValue, ResolvedOperation, Setting, settings},
    frame::{Frame, setup_frame},
};
use chipwise_cam::spec::OpKind;
use serde::Serialize;
use serde_json::{Value, json};
use std::{env, fs, path::Path, time::Instant};
mod benchmark;
mod evidence;
mod review;
mod timeline;
use evidence::Row;

#[derive(Serialize)]
struct Operation {
    id: String,
    name: String,
    kind: OpKind,
    engagement_pct: Option<f64>,
    faces: Vec<u64>,
    floor_leave: Option<f64>,
    wall_leave: Option<f64>,
}

fn operations(
    plan: &chipwise::Plan,
    resolved: &[ResolvedOperation],
    replay: &chipwise::replay::Replay,
) -> Result<Vec<Operation>> {
    replay
        .ops
        .iter()
        .map(|id| {
            let op = plan
                .job()
                .operations
                .iter()
                .find(|o| o.id == *id)
                .ok_or("Missing operation")?;
            let selection = resolved
                .iter()
                .find(|o| o.id == *id)
                .ok_or("Missing resolved operation")?;
            let number = |k: &Setting| match selection.option(k)?.effective.as_ref()? {
                OptionValue::Number(n) => Some(*n),
                _ => None,
            };
            Ok(Operation {
                id: id.clone(),
                name: op.name.clone(),
                kind: op.kind,
                engagement_pct: number(&settings::ENGAGEMENT)
                    .filter(|pct| *pct > 0. && *pct <= 100.),
                faces: selection
                    .targets
                    .as_ref()
                    .map(|t| t.faces.clone())
                    .unwrap_or_default(),
                floor_leave: number(&settings::LEAVE_FLOORS),
                wall_leave: number(&settings::LEAVE_WALLS),
            })
        })
        .collect()
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn document(part: Part, bytes: &[u8]) -> Result<Document> {
    let input: Value = serde_json::from_slice(bytes)?;
    let value = input.get("draft").unwrap_or(&input);
    if value.get("engine").is_none() {
        return Ok(Document::load(part, &serde_json::to_vec(value)?)?);
    }
    let draft = read_draft(value.clone())?;
    if !draft.engine.step.sha256.is_empty() && draft.engine.step.sha256 != part.sha256() {
        return Err("Draft is bound to a different STEP file".into());
    }
    if let Some(issue) = draft.limitations_details().first() {
        return Err(format!("Unsupported draft option {} ({})", issue.field, issue.text).into());
    }
    let job = draft.prepare_for_plan(part.inner())?;
    Ok(Document::new(part, job))
}

fn stock_exclusion(sampled: usize, audit: &chipwise::replay::StockAudit) -> Option<&'static str> {
    if sampled != 0 || audit.contacts != 0 {
        Some("Replay stock contacts make attribution unreliable.")
    } else if !audit.is_clear() {
        Some("Continuous stock clearance is unresolved. Attribution skipped.")
    } else {
        None
    }
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let (step, job, out, mode) = match args.as_slice() {
        [step, job, out] => (step, job, out, ""),
        [flag, step, job, out] if matches!(flag.as_str(), "--timeline" | "--benchmark") => {
            (step, job, out, flag.as_str())
        }
        _ => {
            return Err(
                "Usage: cut_quality [--timeline | --benchmark] STEP JOB.json REPORT_DIRECTORY"
                    .into(),
            );
        }
    };
    let start = Instant::now();
    let doc = document(Part::from_step(&fs::read(step)?)?, &fs::read(job)?)?;
    let import_s = start.elapsed().as_secs_f64();
    let engine = Engine::new(EngineOptions::default());
    let start = Instant::now();
    let plan = engine.plan(&doc, &PlanControl::default())?;
    let plan_s = start.elapsed().as_secs_f64();
    let start = Instant::now();
    let verification = engine.verify(&doc, &plan, &SimControl::default())?;
    let verify_s = start.elapsed().as_secs_f64();
    let start = Instant::now();
    let post = engine.evaluate_post(&doc, &plan, &verification, &PostRequest::default())?;
    let post_s = start.elapsed().as_secs_f64();
    let observation_start = Instant::now();
    let out = Path::new(out);
    fs::create_dir_all(out)?;
    let resolved = doc.resolve(&plan)?;
    let mut setups = Vec::new();
    for (ordinal, sim) in verification.setups().iter().enumerate() {
        let replay = sim.replay();
        let stock = sim.stock();
        let frame = setup_frame(plan.planned(), Some(sim.setup()))?;
        let ops = operations(&plan, &resolved, replay)?;
        let skip = if !sim.posted() {
            Some("No posted NC. Planned fallback excluded.")
        } else if !sim.stock_chain_complete() {
            Some("Posted replay or incoming stock chain incomplete.")
        } else {
            stock_exclusion(stock.collisions.len(), sim.continuous_stock())
        };
        if mode == "--benchmark" {
            let observation = if skip.is_none() {
                Some(benchmark::measure(
                    sim,
                    &ops,
                    frame,
                    ordinal + 1 == verification.setups().len(),
                )?)
            } else {
                None
            };
            setups.push(json!({
                "id": sim.setup(), "skip": skip, "ops": ops,
                "pitch": stock.grid().pitch, "timing": sim.motion().timing,
                "transferred": replay.transferred, "tolerance_mm": replay.tolerance,
                "stock_collisions": stock.collisions.len(), "program": replay.program,
                "observation": observation,
            }));
            continue;
        }
        if mode == "--timeline" {
            let records = if skip.is_none() {
                timeline::capture(
                    replay.machine.as_ref(),
                    stock,
                    &sim.motion().moves,
                    &replay.tools,
                    frame,
                )?
            } else {
                vec![]
            };
            setups.push(json!({
                "id": sim.setup(), "skip": skip, "ops": ops,
                "pitch": stock.grid().pitch, "seconds": sim.motion().total,
                "timing": sim.motion().timing, "transferred": replay.transferred,
                "program": replay.program, "moves": records,
            }));
            continue;
        }
        let mut rows = Vec::new();
        let mut events = Vec::new();
        let mut finish = Vec::new();
        if skip.is_none() {
            rows = evidence::measure(
                replay.machine.as_ref(),
                stock,
                &sim.motion().moves,
                &replay.tools,
                &ops,
                frame,
            );
            events = review::events(&rows, &ops);
            if ordinal + 1 == verification.setups().len() {
                finish = review::finish(stock, &ops, frame, replay.tolerance)?;
            }
        }
        eprintln!(
            "{} · {} moves · {} intervals · {} final regions · {}",
            sim.setup(),
            rows.len(),
            events.len(),
            finish.len(),
            skip.unwrap_or("posted")
        );
        setups.push(json!({
            "id": sim.setup(), "skip": skip, "ops": ops,
            "pitch": stock.grid().pitch, "seconds": sim.motion().total,
            "timing": sim.motion().timing, "transferred": replay.transferred,
            "tolerance_mm": replay.tolerance, "stock_collisions": stock.collisions.len(),
            "program": replay.program, "events": events, "finish": finish, "moves": rows
        }));
    }
    if mode == "--benchmark" {
        let report = json!({"schema":1,"sha256":doc.part().sha256(),"decisions":post.decisions,"setups":setups,
            "wall_s":{"import":import_s,"plan":plan_s,"verify":verify_s,"post":post_s,
                "observation":observation_start.elapsed().as_secs_f64()}});
        fs::write(
            out.join("benchmark.json"),
            serde_json::to_vec_pretty(&report)?,
        )?;
        return Ok(());
    }
    let report = json!({"part":step,"sha256":doc.part().sha256(),"decisions":post.decisions,"setups":setups});
    if mode == "--timeline" {
        let mut writer = std::io::BufWriter::new(fs::File::create(out.join("timeline.json"))?);
        serde_json::to_writer(&mut writer, &report)?;
        return Ok(std::io::Write::flush(&mut writer)?);
    }
    let data = serde_json::to_string(&report)?;
    fs::write(out.join("quality.json"), &data)?;
    fs::write(out.join("quality.html"), html(&data))?;
    Ok(())
}

fn html(data: &str) -> String {
    include_str!("report.html").replace("__REPORT__", &data.replace('<', "\\u003c"))
}

#[cfg(test)]
mod tests;
