# Repeated endpoints in link clearance

Editing only the bottom pass angle leaves the incoming stock intact.
On a warm engine with a cached boundary mesh, timers around the linker's
stock sweeps on a 90° edit recorded 587 ms across 23 calls on the pocket
and 443 ms across 29 calls on the block (calls over 20 µs). This measures
new linking work, separate from replaying a reused operation's stock reads.

A stationary link question can have two identical endpoint samples.
[DistanceSource](../../crates/chipwise-contact/src/clearance/scene.rs)
requires a fixed snapshot throughout a sweep. Within one pass the tool,
query, margin and refinement mode also stay fixed. Reuse the first
nonviolating certificate only at a bit-identical second tip and axis.
Charge both samples, poll cancellation, retain open probes and evaluate
the full travel interval. A loop can still collide in the middle.
The fallback pass samples independently. No entry survives the sweep.

## Wall time in milliseconds

Baseline 9cf983be9 and the same checkout with the endpoint change.
Apple M4 Max, quick profile, two Rayon threads, four processes per build
in AB, BA, AB, BA order. Each cell gives the median before and after.
Total includes planning, verification and post evaluation. STEP loading,
editing, stale checks and comparison are outside the timers.

| Job | Revision | Plan | Total |
| --- | --- | ---: | ---: |
| Pocket | Initial | 466 → 466 | 586 → 587 |
| | Bottom 90° | 622 → 555 | 655 → 588 |
| | Bottom 45° | 309 → 286 | 343 → 320 |
| | Bottom 60° | 156 → 145 | 189 → 178 |
| | Side −90° | 488 → 475 | 605 → 592 |
| Block | Initial | 1470 → 1466 | 1680 → 1676 |
| | Bottom 90° | 490 → 441 | 566 → 518 |
| | Bottom 45° | 79 → 78 | 158 → 157 |
| | Bottom 60° | 108 → 107 | 186 → 186 |
| | Side −90° | 1438 → 1432 | 1652 → 1646 |

The 90° total ranges were 648–659 → 587–589 ms and 564–581 → 517–521 ms.
Cold costs and several block edits are effectively unchanged. Four samples
give limited precision. These are software results with default engine
options. Neither display time nor physical cutting was measured.

## Reproduce

Save the snippet as `crates/chipwise/examples/sweep_edits.rs` on each
revision. From the root in the project shell build each executable with
`cargo build --locked --profile quick -p chipwise --example sweep_edits`.
Set `RAYON_NUM_THREADS=2` for all runs. Run each binary once with
`COMPARE=1` and compare stdout with `cmp`. Both passed with identical
output. This also checks each revision against a new engine sharing
the loaded part using [differences](../../crates/chipwise/examples/slicer_client.rs).
For timing run the two binaries in the order above with COMPARE unset.
Take the median of individual sums for total. Each job starts with a new
engine and applies the edits cumulatively. The last edit changes the
upstream side operation with the bottom angle still at 60°.

```rust
#[allow(dead_code)]
mod slicer_client;
use chipwise::{Engine, EngineOptions, Part};
use slicer_client::*;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    for (id, profile) in [
        ("small-pocket.step", PROFILES[0]),
        ("tall-block.step", PROFILES[1]),
    ] {
        let part = Part::from_step(&std::fs::read(format!("cam/fixtures/coupons/{id}"))?)?;
        let mut doc = document(&part, id, &Choices::new(profile))?;
        let engine = Engine::new(EngineOptions::default());
        let mut prior: Option<Outcome> = None;
        for n in [0, 90, 45, 60, -90] {
            if n > 0 {
                doc.edit(|job| {
                    job.operations
                        .iter_mut()
                        .find(|o| o.id == FACE_BOTTOM)
                        .unwrap()
                        .overrides
                        .insert("pass_angle_deg".into(), n.into());
                });
            }
            if n < 0 {
                doc.edit(|job| set_index(job, FACE_SIDE, -90.));
            }
            eprintln!("OBS {id} {n}");
            let r = run(&engine, &doc)?;
            eprintln!("FIN {id} {n} {:?}", r.timing);
            if let Some(old) = prior.take() {
                assert!(matches!(
                    engine.evaluate_post(
                        &doc,
                        &r.plan,
                        &old.verification,
                        &chipwise::PostRequest::default()
                    ),
                    Err(chipwise::Error::Stale)
                ));
            }
            if std::env::var_os("COMPARE").is_some() {
                let cold = run(&Engine::new(EngineOptions::default()), &doc)?;
                assert_eq!(differences(&r, &cold), Vec::<String>::new());
                for setup in r.plan.setups() {
                    println!(
                        "{id} {n} {setup} {:?} {:?} {:?} {:?} {:?}",
                        r.plan.toolpaths(setup),
                        r.removed_mm3(setup),
                        r.finding_ids(),
                        r.posted.decisions,
                        r.posted.files
                    );
                }
            }
            prior = Some(r);
        }
    }
    Ok(())
}
```
