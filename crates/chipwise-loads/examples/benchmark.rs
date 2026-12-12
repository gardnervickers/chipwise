//! Offline replay benchmark. One untimed calibration round per mode followed by
//! rotating trials. Measures analyze(), excluding I/O, fingerprinting and summaries.
use chipwise_feeds::{
    ProfileSnapshot,
    physics::{LimitId, Limits},
};
mod fixtures;
use chipwise_loads::{Analysis, Policy, ReplayConfig, analyze};
use chipwise_toolpath::ToolpathDocument;
use fixtures::{coupon, rib};
use std::{collections::BTreeMap, time::Instant};

const FORCE_N: f64 = 105.0;
const MODES: [(&str, f64, Option<f64>); 3] = [
    ("fixed", 0.4, None),
    ("adaptive", 0.4, Some(0.05)),
    ("dense", 0.05, None),
];

#[derive(Default)]
struct Run {
    times_ms: Vec<f64>,
    peaks: BTreeMap<usize, f64>,
    samples: usize,
    power_pct: f64,
    torque_pct: f64,
    integrated_mm3: f64,
    stock_mm3: f64,
    overloaded_mm: f64,
}

impl Run {
    fn summarize(&mut self, analysis: &Analysis) {
        let report = &analysis.report;
        self.samples = report.samples.len();
        self.stock_mm3 = report.stock_removed_mm3;
        self.integrated_mm3 = report.predicted_removed_mm3.expect("complete sampling");
        for s in &report.samples {
            if s.reading.loads.unwrap().peak_resultant_force_n > FORCE_N {
                self.overloaded_mm += s.distance_mm.unwrap();
            }
            let peak = self.peaks.entry(s.lowered_move).or_default();
            *peak = peak.max(s.reading.loads.unwrap().peak_resultant_force_n);
            for margin in &s.reading.margins {
                let pct = 100.0 * margin.actual.unwrap() / margin.bound;
                match margin.id {
                    LimitId::PowerKw => self.power_pct = self.power_pct.max(pct),
                    LimitId::TorqueNm => self.torque_pct = self.torque_pct.max(pct),
                    _ => {}
                }
            }
        }
    }

    fn print(&self, name: &str, mode: &str, dense: &Run) {
        let n = self.times_ms.len();
        let median = self.times_ms[n / 2].midpoint(self.times_ms[(n - 1) / 2]);
        assert!(self.peaks.keys().eq(dense.peaks.keys()));
        let mut worst = 0.0_f64;
        let mut misses = 0;
        for (id, &reference) in &dense.peaks {
            let value = self.peaks[id];
            worst = worst.max(reference - value);
            misses += usize::from(reference > FORCE_N && value <= FORCE_N);
        }
        let peak = self.peaks.values().copied().fold(0.0, f64::max);
        let over = self.peaks.values().filter(|&&v| v > FORCE_N).count();
        println!(
            "{name},{mode},{n},{},{median:.3},{:.5},{:.5},{peak:.4},{:.4},{:.4},{worst:.4},{over},{misses},{:.4}",
            self.samples,
            self.stock_mm3,
            self.integrated_mm3,
            self.power_pct,
            self.torque_pct,
            self.overloaded_mm
        );
    }
}

fn main() {
    let reps: usize = std::env::args()
        .nth(1)
        .map_or(7, |v| v.parse().expect("integer repetitions"));
    assert!(reps > 0);
    let profile: ProfileSnapshot = serde_json::from_str(include_str!("profile.json")).unwrap();
    let mut stock: ReplayConfig = serde_json::from_str(include_str!("stock.json")).unwrap();
    // Keep the dense run inside the same path probe budget as its peers.
    stock.angular_samples = 88;
    let policy = Policy {
        limits: Limits {
            max_force_n: Some(FORCE_N),
            max_chip_mm: Some(0.045),
            ..Default::default()
        },
        feed_cap_mm_min: Some(650.0),
    };
    let passes = ToolpathDocument::from_json_str(include_str!("path.json")).unwrap();
    let steady = coupon(&[[4., 7.], [20., 7.]], 360.);
    println!(
        "case,mode,reps,samples,median_ms,stock_mm3,integrated_mm3,peak_force_n,peak_power_pct,peak_torque_pct,max_move_under_n,force_over_moves,missed_force_over_moves,force_over_mm"
    );
    for (name, doc) in [
        ("steady", steady),
        ("passes", passes),
        ("rib", rib(300.)),
        ("fast_rib", rib(450.)),
    ] {
        let mut runs: [Run; 3] = Default::default();
        let mut baseline = None;
        for round in 0..=reps {
            for offset in 0..3 {
                let i = (round + offset) % 3;
                let (_, step, adaptive) = MODES[i];
                let config = ReplayConfig {
                    path_step_mm: step,
                    adaptive_step_mm: adaptive,
                    ..stock
                };
                let start = Instant::now();
                let result = analyze(&profile, None, policy, &doc, config).unwrap();
                let ms = start.elapsed().as_secs_f64() * 1000.0;
                let fingerprint = result
                    .stock
                    .material_fingerprint()
                    .expect("replay identity");
                assert_eq!(
                    fingerprint,
                    *baseline.get_or_insert(fingerprint),
                    "stock changed for {name}"
                );
                if round == 0 {
                    runs[i].summarize(&result);
                } else {
                    assert_eq!(result.report.samples.len(), runs[i].samples);
                    runs[i].times_ms.push(ms);
                }
            }
        }
        for run in &mut runs {
            run.times_ms.sort_by(f64::total_cmp);
        }
        for (run, (mode, _, _)) in runs.iter().zip(MODES) {
            run.print(name, mode, &runs[2]);
        }
    }
}
