//! Runs the kernel on one level file and prints the motions as JSON.
//!
//! Input: first line `RADIUS WIDTH_OF_CUT`, then `D n x y ...` domain rings
//! and `M n x y ...` material rings.

use chipwise_adaptive::{Input, Kind, P, plan};

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: adaptive-drv LEVEL.txt");
    let text = std::fs::read_to_string(path).expect("readable level file");
    let mut lines = text.lines();
    let head: Vec<f64> = lines
        .next()
        .expect("header")
        .split_whitespace()
        .map(|v| v.parse().expect("number"))
        .collect();
    let (mut domain, mut material) = (Vec::new(), Vec::new());
    for line in lines {
        let mut words = line.split_whitespace();
        let Some(tag) = words.next() else { continue };
        let values: Vec<f64> = words.skip(1).map(|v| v.parse().expect("number")).collect();
        let ring: Vec<P> = values.chunks_exact(2).map(|c| [c[0], c[1]]).collect();
        match tag {
            "D" => domain.push(ring),
            "M" => material.push(ring),
            _ => panic!("unknown ring tag {tag}"),
        }
    }
    let started = std::time::Instant::now();
    let out = plan(&Input {
        radius: head[0],
        width_of_cut: head[1],
        domain,
        material,
        cell: None,
        link_clearance: std::env::var("ADAPTIVE_LINK_CLEARANCE")
            .ok()
            .map(|v| v.parse().expect("number")),
        min_clearing_width: std::env::var("ADAPTIVE_MIN_WIDTH")
            .ok()
            .map(|v| v.parse().expect("number")),
        trochoid_width: std::env::var("ADAPTIVE_TROCHOID_WIDTH")
            .ok()
            .map(|v| v.parse().expect("number")),
    });
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let mut load = out.load.clone();
    load.sort_by(f32::total_cmp);
    let q = |f: f64| {
        load.get(((load.len() as f64 - 1.0) * f) as usize)
            .copied()
            .unwrap_or(0.0)
    };
    let mut json = format!(
        "{{\"ms\":{ms:.3},\"target_mm2\":{:.3},\"left_mm2\":{:.3},\"passes\":{},\"rejected\":{},\"lifted_for_contact\":{},\"load_p50\":{:.3},\"load_p95\":{:.3},\"load_max\":{:.3},\"paths\":[",
        out.target_area,
        out.left_area,
        out.passes,
        out.rejected_passes,
        out.lifted_for_contact,
        q(0.5),
        q(0.95),
        q(1.0),
    );
    for (n, motion) in out.motions.iter().enumerate() {
        let t = match motion.kind {
            Kind::Cut => 0,
            Kind::Link => 1,
            Kind::Lift => 2,
            Kind::Helix => 3,
        };
        if n > 0 {
            json.push(',');
        }
        json.push_str(&format!("{{\"t\":{t},\"p\":["));
        for (k, p) in motion.points.iter().enumerate() {
            if k > 0 {
                json.push(',');
            }
            json.push_str(&format!("[{:.4},{:.4}]", p[0], p[1]));
        }
        json.push_str("]}");
    }
    json.push_str("]}");
    println!("{json}");
}
