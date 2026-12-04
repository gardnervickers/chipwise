use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let out = PathBuf::from(args.next().ok_or("usage: s6-flow OUTPUT LEVEL.json ...")?);
    fs::create_dir_all(&out)?;
    for input in args {
        let level: s6_flow::Level = serde_json::from_slice(&fs::read(input)?)?;
        let plan = s6_flow::plan(&level)?;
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
