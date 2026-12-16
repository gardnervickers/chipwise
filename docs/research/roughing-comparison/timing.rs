//! Time actual driver chords in the shared XYZ model. Report the known
//! planar portion only. Each vertical clearance event breaks the run.
use chipwise_camcore::link::TransferTiming;
use chipwise_geom::Unit3;
use chipwise_kinematics::{MachineModel, Setup};
use chipwise_toolpath::Feed;
use serde_json::{Value, json};
use std::fs;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let model = MachineModel::from_path("crates/chipwise-kinematics/profiles/xyz.json")?;
    let rapid = model.machine().max_rapid_mm_min.unwrap();
    let clock = TransferTiming::held(model, Setup::default(), Unit3::Z, false);
    for path in std::env::args().skip(1) {
        let data: Value = serde_json::from_slice(&fs::read(path)?)?;
        let mut times = Vec::new();
        for rates in [[600., 1200., rapid, 600.], [600., 12000., rapid, 150.]] {
            let mut run = Vec::new();
            let mut total = 0.;
            for m in data["paths"].as_array().ok_or("missing paths")? {
                let kind = m["t"].as_u64().filter(|&k| k < 4).ok_or("bad kind")? as usize;
                let points: Vec<[f64; 2]> = serde_json::from_value(m["p"].clone())?;
                if kind == 2 {
                    total += clock.seconds(&run, rapid);
                    run.clear();
                }
                let feed = if kind == 2 {
                    Feed::Rapid
                } else {
                    Feed::PerMinute(rates[kind])
                };
                for pair in points.windows(2) {
                    let [a, b] = [pair[0], pair[1]].map(|[x, y]| [x, y, 0.]);
                    if (a[0] - b[0]).hypot(a[1] - b[1]) > 1e-6 {
                        run.push((a, b, feed));
                    }
                }
                if kind == 2 {
                    total += clock.seconds(&run, rapid);
                    run.clear();
                }
            }
            times.push(total + clock.seconds(&run, rapid));
        }
        println!("{}", json!({"xyz_s": times[0], "return_rates_s": times[1]}));
    }
    Ok(())
}
