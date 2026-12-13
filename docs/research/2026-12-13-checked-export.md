# Export after replay

On the bearing job an export spent about 380 ms emitting a program which
verification had just emitted and checked. The edited program has 3,249,401
bytes of text, but the checked result including machine mappings and
readback charges 88,438,221 bytes. The 32 MiB checked post store rejected
it. Small programs fit, but the engine still called the fresh emitter.

## What the engine can use

Only built-in posts can hit this path. Validate the document, plan and
verification first. Resolve the requested dialect, lower the actual motion
and certify the options as before. Consult the same posting key as replay,
including motion inputs, assignments, resolved options including runtime
fields, operation names, work offset and all header comments. A missing
key, disabled store, changed input or eviction takes the fresh emitter.
This assumes deterministic built-in posting and the existing fingerprints.

For release the checked program supplies its exact text and which operation
indices have at least one physical motion line. A full hit derives those
indices from the line mapping. When the full post exceeds the byte limit,
one smaller record can retain those two outputs in otherwise unused space.
Only successful keyed posting during replay populates the store. The smaller
record cannot supply line mapping, verification or replay. On export both
paths recompute instruction identity from text and run the same release
decision with current findings, holds and acceptance. File names come from
the current request. The public entry accepting an arbitrary dialect always
uses fresh emission.

One mutex covers the four entries and 32 MiB. The extra record charges its
key and handle, Arc counts, struct, string capacity and boxed indices.
A full insertion has priority. Count and byte pressure drop the extra record
without changing full eviction order. Transient readers may hold an Arc
after eviction. No complete checked program is held by that record.

## Qualification

The face coupon compares an engine with posting evidence against an empty
engine using the same verification. A new filename leaves instructions
unchanged. A G28 change produces different instructions and holds export.
New header, operation name and motion cases compare with fresh posting
while presenting an old lowering. An injected oversized charge exercises
the extra record with real checked output. The test also removes all
physical lines, checks count and byte boundaries, and verifies the reference
count of the full program. A second check sets the actual checked budget
to the changed program text length plus 1,024 bytes. The built-in post
then stores only the G28 projection. The test verifies an Arc hit on that
record and an identical hold without a file against the empty engine's
decision on the original verification.

Acceptance alone cannot flip a hold under the current release policy.
Only errors block, and errors cannot be accepted. With identical candidate
text, adding an error holds release even if its ID is accepted. Removing
the error restores eligibility. This is independent of machine validation.

## Paired post measurements

M4 Max on f8d96f05d over 8ab56df42. Use the
[bearing driver](../../crates/chipwise/examples/bearing_edit_latency.rs)
with mode `both`, quick profile, two Rayon workers, priority 15 and
`CHIPWISE_PREVIEW_PROFILE=1`. Insert the following in observe just before
building Outcome. In PostingTraces time constructing the oversized Export
and log its bytes() after construction. No disk NC output.

```rust
let other = Engine::new(EngineOptions::default());
for round in 0..4 {
    let mut engines = [("empty", &other), ("warm", engine)];
    if round % 2 == 1 { engines.reverse(); }
    for (kind, selected) in engines {
        let start = Instant::now();
        let result = selected.evaluate_post(doc, &plan, &verification, &PostRequest::default())?;
        let micros = start.elapsed().as_micros();
        assert_eq!(posted, result);
        eprintln!("PAIR,{label},{round},{kind},{micros},{}", result.files.len());
    }
}
```

Both sides receive the same lowering evidence. The empty engine has no
prior checked program and an export miss does not populate its store.
All 16 pairs agreed on every output and decision. The driver also checked
the changed job against a separate import, plan, verification and post.

```sh
{ echo edit,round,engine,us,files; grep '^PAIR,' run.log | cut -d, -f2-; } > export.csv
python3 scripts/bench_compare.py export.csv --key edit --round round --repeats 4 \
  --base engine=empty --cand engine=warm --metric us --same files --require files=1
```

| Post only, median ms | Empty | Warm |
| --- | ---: | ---: |
| Initial plan | 461.0 | 74.6 |
| No-op | 458.4 | 74.0 |
| Feed edit | 451.9 | 74.6 |
| Independent edited plan | 471.3 | 74.2 |

The edited export record charged 3,249,593 bytes. Constructing a record
during verification took 0.26–0.53 ms across the three builds. The no-op
already had the same key. The process reached 6,630,604,800 resident
bytes including two imports. The driver measured a first preview at 61 ms,
the edited last operation at 189 ms, planning at 204 ms, verification
another 617 ms and export another 76 ms, about 897 ms in all. Initial
planning alone took 34.6 seconds. These are one job and one session.
The paired values isolate posting and do not measure session variability,
desktop rendering, physical performance or a speedup in initial planning.
