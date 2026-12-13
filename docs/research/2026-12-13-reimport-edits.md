# Changing one planning dependency at a time

## Same saved job, different geometry

Two imports of small-pocket.step can have the same checksum, revision,
bounds and authored job but different triangle meshes. A 0.0005 mm ceiling
on mesh deflection changed the rotary motion and posted program in this
case. The same physical feature can produce different discretized answers.
A STEP checksum alone would therefore make a poor geometry key.

The [edit regression](../../crates/chipwise/tests/interactive_edits.rs)
switches from the ordinary mesh to the tighter one and back, then continues
with stock, tool, order, machine, unsupported orientation, different part
and return. Each oracle reimports STEP independently and gets a new engine.
It clones the authored Job to avoid normalizing command and method fields
during load. In each direction the test requires different motion and files
for the two meshes, and refuses the previous plan and verification.
The old and new job bytes must remain identical across the mesh change.

This exercises the existing rules. Part::geometry_key includes the actual
analysis, mesh and model. A plan belongs to its document snapshot and
verification covers a particular plan. Equivalent motion never grants a
different plan authority to release.

## Isolated measurements

Apple M4 Max, quick profile, two Rayon threads. Use the same pocket job
on pm728vt. Start a separate session for every row, run the unedited job
once, then measure just one change. The comparison uses 920153138 before
later optimizations and 1eaeed1bc after them. Both default to zero section
reservation. Timings are means of two runs in ms, rounded independently.
First is the first linked path of the first operation in the edited order.
Plan includes that interval. Total includes verification and release
evaluation. Fresh uses the edited job on a separate engine with newly
imported geometry. Import, editing, comparison and display are excluded.

| Edit | Earlier total | First | Plan | Verify | Post | Total | Fresh | Total with 8 MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Tighter mesh | 695 | 69 | 468 | 147 | 8 | 624 | 608 | 622 |
| Top tool em8 to em6 | 246 | 30 | 134 | 97 | 9 | 239 | 500 | 235 |
| Machine xyza-table | 639 | 30 | 443 | 121 | 10 | 574 | 532 | 573 |
| Face side before top | 474 | 18 | 357 | 107 | 9 | 472 | 513 | 469 |
| Add 0.5 mm top stock | 561 | 30 | 431 | 103 | 9 | 543 | 512 | 530 |
| Unchanged | 20 | 6 | 10 | 3 | 8 | 21 | 507 | 21 |

The tool edit saved 261 ms against fresh on the later build. Machine,
stock and mesh edits took 42, 31 and 16 ms longer than fresh in this
order. Only the warm call records progress and preview. Fresh always runs
last. The two builds ran separately, with sections on, off, off, on for
the earlier build and off, on, on, off for the later one. Small deltas are
inconclusive. These times cover one CPU and exclude display.

## Does the first call pay extra?

On 1eaeed1bc give both paths identical progress and preview callbacks.
Run mesh, tool, machine and stock in that order. Within each case, repeat
the isolated comparison four times, constructing a new pair of engines
and priming only the session engine each time. Keep the same edited
document for the session side and reimport for fresh. In two processes
use warm first, fresh first, fresh first, warm first. Reverse that order
in a third process. All 48 pairs agreed.

| Edit | First pair, warm first twice | First pair, fresh first | Range across nine later pairs |
| --- | ---: | ---: | ---: |
| Mesh | +19, +11 | −26 | −17 to −6 |
| Tool | −255, −257 | −273 | −268 to −254 |
| Machine | +46, +40 | −46 | −13 to +4 |
| Stock | +35, +27 | −34 | −21 to −2 |

Values are warm minus fresh through post in ms. On machine, stock and
mesh the first pair penalty followed call order. These runs do not
establish a persistent warm regression or identify which process state
caused the effect. On the tool change, the bottom operation interval
from progress to linked preview averaged about 2 ms warm and 221–226 ms
fresh. This interval includes settlement of preceding stock.

All six warm records matched byte for byte across both builds, with and
without the section reservation, and with a separate trace-disabled run
on 920153138. The per-run oracle additionally checks setup entry, incoming
and pre-operation stock by native material and cutting fingerprints.
The permanent regression also passed on NixOS with two Rayon threads.
These checks can catch stale reuse but do not prove machining accuracy.

## Reproduction

Run the permanent regression in a project shell. Include the dense
two-setup case with identical downstream material and changed history.
Repeat with CHIPWISE_DISABLE_TRACE_REUSE=1.

```sh
RAYON_NUM_THREADS=2 cargo test --locked --offline --profile quick -p chipwise \
    --test interactive_edits -- --include-ignored --test-threads=1 --nocapture
```

For isolated timing, copy the test module into a temporary sibling test
on each build. Bring in Trace and observe from
[edit_latency](../../crates/chipwise/examples/edit_latency.rs) and add
the test below. Use the module's existing imports plus chipwise::PlanControl,
std::sync::Mutex and std::time::{Duration, Instant}. For cross-process
comparison, insert the [composition diagnostic](2026-12-13-planning-composition.md#independent-cross-build-check)
at the indicated point with EVIDENCE=1. Filter for lines starting with
`["pocket"` and compare with cmp. Run this test alone with --nocapture.
Use SECTIONS=1 to reserve 8 MiB and unset it for default runs.

```rust
#[test]
fn isolated_edits() {
    let bytes = include_bytes!("../../../cam/fixtures/coupons/small-pocket.step");
    let base = job_for("small-pocket.step", bytes);
    let fine = Document::new(
        Part::from_step_with_mesh_limit(bytes, 0.0005).unwrap(),
        base.job().clone(),
    );
    assert_eq!(base.rev(), fine.rev());
    assert_eq!(base.save(), fine.save());
    assert!(base.part().inner().mesh != fine.part().inner().mesh);
    let changed = |edit: fn(&mut chipwise::Job)| {
        let mut doc = base.clone();
        doc.edit(edit);
        doc
    };
    for (label, doc) in [
        ("mesh", fine),
        (
            "tool",
            changed(|j| {
                j.operations[0]
                    .overrides
                    .insert("tool".into(), json!("em6"));
            }),
        ),
        ("machine", changed(|j| j.machine = PROFILES[1].into())),
        (
            "order",
            changed(|j| {
                j.reorder_operations(ROTARY, &[FACE_SIDE.into(), FACE_TOP.into(), ROUGH.into()])
                    .unwrap()
            }),
        ),
        (
            "stock",
            changed(|j| {
                let Stock::Relative { z_max, .. } = &mut j.stock else {
                    panic!()
                };
                *z_max += 0.5;
            }),
        ),
        ("noop", base.clone()),
    ] {
        let mut options = EngineOptions::default();
        options.section_cache_bytes = if std::env::var_os("SECTIONS").is_some() {
            8 * 1024 * 1024
        } else {
            0
        };
        let engine = Engine::new(options);
        let old = run(&engine, &base).unwrap();
        let (warm, trace) = observe(
            &engine,
            &doc,
            if label == "order" {
                FACE_SIDE
            } else {
                FACE_TOP
            },
        )
        .unwrap();
        eprintln!("FOCUS {label} {:?}", trace.focus);
        let fresh_doc = Document::new(
            if label == "mesh" {
                Part::from_step_with_mesh_limit(bytes, 0.0005).unwrap()
            } else {
                Part::from_step(bytes).unwrap()
            },
            doc.job().clone(),
        );
        let fresh = run(&Engine::new(EngineOptions::default()), &fresh_doc).unwrap();
        eprintln!("{label} {:?} {:?}", warm.timing, fresh.timing);
        compare(label, &warm, &fresh);
        let out = &warm;
        let (name, mode) = ("pocket", "warm");

        // Insert the cross-build diagnostic here.
        if label != "noop" {
            assert!(matches!(
                engine.verify(&doc, &old.plan, &SimControl::default()),
                Err(Error::Stale)
            ));
            assert!(matches!(
                engine.evaluate_post(&doc, &warm.plan, &old.verification, &PostRequest::default()),
                Err(Error::Stale)
            ));
        }
    }
}
```
