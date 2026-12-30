//! Order-balanced comparison producer. Build once, then run this ignored
//! test via bench_run.py using the same selected workload and Rayon count.
#[allow(dead_code)]
#[path = "../examples/slicer_client.rs"]
mod slicer_client;

use std::{io, time::Duration};

use chipwise::{Document, Engine, EngineOptions, Part};
use chipwise_sim::motion::Feed;
use serde::Serialize;
use sha2::{Digest, Sha256};
use slicer_client::{Choices, FACE_TOP, Outcome, PROFILES, document, run};

struct Evidence(Sha256);

impl io::Write for Evidence {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Evidence {
    fn append(&mut self, value: impl Serialize) {
        // Newlines also delimit adjacent top-level scalar encodings.
        serde_json::to_writer(&mut *self, &value).unwrap();
        self.0.update(b"\n");
    }
}

fn evidence(out: &Outcome) -> String {
    let mut evidence = Evidence(Sha256::new());
    evidence.append(&out.plan.planned().programs);
    for file in &out.posted.files {
        evidence.append((&file.setup, &file.name, &file.text));
    }
    evidence.append(&out.posted.decisions);
    for setup in out.verification.setups() {
        evidence.append((setup.setup(), setup.posted(), setup.stock_chain_complete()));
        evidence.append(&setup.stock().summary);
        evidence.append(&setup.stock().regions);
        evidence.append(&setup.stock().collisions);
        evidence.append(&setup.replay().tools);
        evidence.append((setup.motion().timing, setup.motion().total.to_bits()));
        for motion in &setup.motion().moves {
            let feed = motion.feed.map(|feed| match feed {
                Feed::PerMin(value) => ("per-minute", value.to_bits()),
                Feed::PerRev(value) => ("per-revolution", value.to_bits()),
                Feed::InverseTime(value) => ("inverse-time", value.to_bits()),
            });
            evidence.append((
                motion.kind,
                motion.interp as u8,
                motion.gauge_length.to_bits(),
                motion.spindle_rpm.map(f64::to_bits),
                motion.semantic,
                feed,
            ));
            evidence.append((
                motion.from,
                motion.to,
                motion.t0.to_bits(),
                motion.t1.to_bits(),
                motion.blend_mm.to_bits(),
                motion.source,
                motion.op,
                motion.tool,
                motion.line,
                motion.is_non_cutting(),
            ));
        }
    }
    format!("{:x}", evidence.0.finalize())
}

fn workload(name: &str) -> Document {
    match name {
        "pocket" => {
            let part = Part::from_step(include_bytes!(
                "../../../cam/fixtures/coupons/small-pocket.step"
            ))
            .unwrap();
            document(&part, "small-pocket.step", &Choices::new(PROFILES[0])).unwrap()
        }
        "bearing" => {
            let part =
                Part::from_step(include_bytes!("../../../cam/samples/bearing-block.step")).unwrap();
            let job = chipwise::config::read_draft(
                serde_json::from_slice(include_bytes!(
                    "../../../cam/samples/bearing-block.job.json"
                ))
                .unwrap(),
            )
            .unwrap();
            assert!(job.limitations_details().is_empty());
            let prepared = job.prepare_for_plan(part.inner()).unwrap();
            Document::new(part, prepared)
        }
        _ => panic!("use CHIPWISE_STOCK8_BENCH=pocket or bearing"),
    }
}

fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.
}

fn peak_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|row| row.strip_prefix("VmHWM:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
#[ignore = "NixOS order-balanced edit latency producer"]
fn measure_stock_clearance() {
    let name = std::env::var("CHIPWISE_STOCK8_BENCH").unwrap();
    let original = workload(&name);
    let engine = Engine::new(EngineOptions::default());
    let initial = run(&engine, &original).unwrap();
    let (operation_id, base_feed, edited_feed) = if name == "bearing" {
        let sim = &initial.verification.setups()[0];
        let op = original
            .job()
            .operations
            .iter()
            .rev()
            .find_map(|candidate| {
                let index = sim.replay().ops.iter().position(|id| *id == candidate.id)?;
                let peak_cut_feed = sim
                    .motion()
                    .moves
                    .iter()
                    .filter_map(|m| {
                        if m.op == Some(index)
                            && !m.is_non_cutting()
                            && let Some(Feed::PerMin(feed)) = m.feed
                        {
                            Some(feed)
                        } else {
                            None
                        }
                    })
                    .max_by(f64::total_cmp)?;
                Some((candidate.id.as_str(), peak_cut_feed))
            })
            .expect("bearing benchmark requires an actually emitted late cutting operation");
        assert!(op.1 > 4.);
        (op.0, op.1, (op.1 * 0.75).floor())
    } else {
        // This neutral edit deliberately preserves the planned geometry.
        (FACE_TOP, 600., 660.)
    };
    let mut edited = original.clone();
    edited.edit(|job| {
        let operation = job
            .operations
            .iter_mut()
            .find(|op| op.id == operation_id)
            .unwrap();
        operation
            .overrides
            .insert("feed_mm_min".into(), serde_json::json!(edited_feed));
    });
    // New revision with the exact original meaning. Keep the original plan
    // alive through the edit as an editor would.
    let mut undone = edited.clone();
    undone.edit(|job| *job = original.job().clone());
    let expected_files = if name == "bearing" { 1 } else { 2 };
    eprintln!("feed edit {operation_id}: {base_feed} to {edited_feed} mm/min");
    println!("BENCH job,edit,plan_ms,verify_ms,post_ms,peak_kib,files,moves,evidence");
    let mut original_evidence = String::new();
    for (label, out) in [
        ("initial", None),
        ("noop", Some(&original)),
        ("feed", Some(&edited)),
        ("undo", Some(&undone)),
    ] {
        let updated = out.map(|doc| run(&engine, doc).unwrap());
        let out = updated.as_ref().unwrap_or(&initial);
        assert_eq!(
            out.posted.files.len(),
            expected_files,
            "{:?}",
            out.posted.decisions
        );
        assert!(out.shortfalls().is_empty(), "{:?}", out.shortfalls());
        assert!(
            out.verification
                .setups()
                .iter()
                .all(|s| s.posted() && s.stock_chain_complete())
        );
        let memory = peak_kib();
        let fingerprint = evidence(out);
        match label {
            "initial" => original_evidence.clone_from(&fingerprint),
            "feed" => {
                assert!(
                    out.posted.files != initial.posted.files,
                    "feed edit did not change emitted NC"
                );
                assert_ne!(fingerprint, original_evidence);
            }
            _ => assert_eq!(fingerprint, original_evidence),
        }
        let motions: usize = out
            .verification
            .setups()
            .iter()
            .map(|s| s.motion().moves.len())
            .sum();
        println!(
            "BENCH {name},{label},{:.3},{:.3},{:.3},{memory},{expected_files},{motions},{fingerprint}",
            milliseconds(out.timing.plan),
            milliseconds(out.timing.verify),
            milliseconds(out.timing.post)
        );
    }
}
