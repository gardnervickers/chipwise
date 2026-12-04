use std::{env, fs, path::PathBuf};

#[derive(serde::Deserialize)]
struct SectionInput {
    #[serde(flatten)]
    level: s6_flow::Level,
    top: Option<f64>,
    depth: Option<f64>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let out = PathBuf::from(args.next().ok_or("usage: s6-flow OUTPUT LEVEL.json ...")?);
    fs::create_dir_all(&out)?;
    let slot_steps = env::var("S6_SLOT_STEPS").as_deref() == Ok("1");
    for input in args {
        let bytes = fs::read(input)?;
        let (level, plan) = if slot_steps {
            let SectionInput { level, top, depth } = serde_json::from_slice(&bytes)?;
            let plan = s6_flow::plan_with_slot_steps(
                &level,
                top.ok_or("slot steps require the section top")?,
                depth.ok_or("slot steps require the section depth")?,
            )?;
            (level, plan)
        } else {
            let level = serde_json::from_slice(&bytes)?;
            let plan = s6_flow::plan(&level)?;
            (level, plan)
        };
        eprintln!(
            "L{}: {} bands, {} passes, {:.2} mm² section residue, {:.0} ms",
            level.level,
            plan.bands,
            plan.passes.len(),
            plan.remaining_mm2,
            plan.plan_wall_ms
        );
        let file = fs::File::create(out.join(format!("level-{}-passes.json", level.level)))?;
        serde_json::to_writer(std::io::BufWriter::new(file), &plan)?;
    }
    Ok(())
}
