# Editing a running plan

[Switchback and Estuary](../../trials/channel-trials.md) · [Kernel edit benchmark](../../benchmarks.md#interactive-edits) · [Browser driver](../../../cam/workbench/tests/browser/editor-responsiveness.mjs)

The benchmark exercises the workbench from a saved document. The existing native edit benchmark isolates dependency reuse in the engine. Keep the two measurements separate. A screenshot waits for browser work and a composited frame. It cannot measure how long an input handler was blocked.

## Reproduce

Use the same optimized build profile, browser, viewport, CPU allocation and worker count on both sides. Start each build with a separate empty workspace. The first opening includes a STEP upload on a cache miss. A subsequent save and open can use the indexed STEP and cached plan. Keep other compilation and rendering jobs off the measurement host.

From the checkout root, with the [native build](../../../README.md#run-the-step-workbench) and Playwright available, run one server per comparison in turn.

```sh
out=$(mktemp -d)
mkdir "$out/jobs"
CHIPWISE_CAM_TIMINGS=1 RAYON_NUM_THREADS=2 target/release/chipwise-cam serve \
  --host 127.0.0.1 --port 8874 --workspace "$out/jobs" >"$out/server.log" 2>&1 &
server=$!
export CHIPWISE_WB_URL=http://127.0.0.1:8874/ CHIPWISE_BENCH_SCENARIO=low
script=cam/workbench/tests/browser/editor-responsiveness.mjs
node "$script" "$out/switchback"
CHIPWISE_BENCH_CASE=docs/trials/fixtures/editor-control \
  CHIPWISE_BENCH_STEP=cam/fixtures/coupons/small-pocket.step \
  CHIPWISE_BENCH_LOW=0.8 CHIPWISE_BENCH_HIGH=1.2 node "$script" "$out/control"
CHIPWISE_BENCH_CASE=docs/trials/fixtures/estuary CHIPWISE_BENCH_PHASES=first \
  CHIPWISE_BENCH_TIMEOUT=300000 node "$script" "$out/estuary"
kill "$server"
for part in switchback control estuary
do
  python3 docs/research/editor/summarize.py "$out/$part/report.json" --workspace "$out/jobs"
done
```

Set `PLAYWRIGHT_MODULE` to an absolute package directory and `CHROMIUM_PATH` to an executable when using a separate installation. The driver forces software WebGL for repeatability. The report contains job IDs, request paths and selected edit bodies. Use trial documents.

## What the clocks mean

- Start is immediately before focusing the field and typing. The Enter record also gives the commit-relative delay. Dispatch is browser event timestamp to the capturing listener. A second animation callback bounds the opportunity to paint. Neither measures physical display scanout.
- Frame gaps include frames with no WebGL submission. Render calls measure CPU submission including synchronous driver waits. The shader info query can wait on earlier GPU work. Its duration alone cannot identify shader compilation cost.
- First path measures installation of the changed operation in the viewport. During the switch-operation probe another path may be selected. The first available sample falls back to completed playback on a cache hit. An empty value means no qualifying frame was sampled. Playable requires the revision's simulation. Server plan completion, browser publication, playback and verification have separate clocks.
- The summary joins server events by job ID and revision. Run browser and server on one host for comparable epoch times. The timing log separates planner queue, engine lock wait, generation, playback lowering, stock sweep, volume creation and verification. A canceled worker reports time from its own start. Use the superseding edit timestamp to distinguish elapsed work from cancellation latency.
- The driver aims at pre-edit tab and operation coordinates and orbits under load. It changes each rougher, restores both, submits three distinct widths, undoes and redoes the final change, applies, downloads and opens the saved job. It compares authored operations, targets, status and times. Estuary uses just the first edit. The [delayed-write test](../../../cam/workbench/tests/browser/pending-edit.browser.mjs) deliberately aims one pixel inside a row. [Controller tests](../../../cam/workbench/tests/preview.test.mjs) also restore the original value before the first write returns.

## Design decisions

Authoring and calculation have different clocks. The editor owns the user's pending text and tool choice. A serialized write queue still owns revision order. The inspector reads the most recent outstanding value for each operation and field, including when the pane is reopened. An earlier reply cannot clear a later input. Projecting undo and redo over the queue allows the next action before the first response. Each history action names its intended edit, so a failed write cannot redirect that action to an earlier successful change. Apply keeps the existing atomic preview boundary.

A server job and revision identify the draft. A retry can replace the whole provisional sequence within one revision. The first sequence number identifies the attempt, and the last identifies a prefix of the operations emitted so far, including refusals. A partial stock request names that exact prefix. An intervening retry or publication invalidates that request. Out-of-order operation reads can display geometry immediately but cannot start partial replay across a gap. The client waits briefly for missing reads and fetches the complete prefix once per observed gap. Superseding a generation aborts path downloads and partial playback. Server-side revision checks still control publication even if cancellation arrives too late to save work.

The distinction between a visible old path and current simulation matters. The existing previous-path labels stay in use. Only the common prefix can keep playing from a prior simulation. The browser's existing comparison of displayed positions and tool ID is a presentation heuristic, not evidence for machining reuse. Feed-only changes may retain old timing until the new replay arrives. Native planning, verification and posting continue to use their own dependency records. No timing measurement or display optimization authorizes a cut.

On an unchanged view, progress needs a status update and a steady face highlight. The old opacity animation redrew the entire scene. Rebuilding unchanged stock outlines and planes also retired WebGL programs, forcing future draws to wait for the graphics queue. Reuse these objects while their visual inputs match, keep the pitch line's layout height while its value is absent, and copy decoded path bytes directly into the typed buffer. The view still uses the original geometry, stock resolution and path density.

## Paired results, December 16, 2026

[Measurements by phase](measurements.json) from one run per variant on a Ryzen 9 5950X, NixOS, Chrome 159.0.8154.58 at 1400 × 850 with SwiftShader, quick profile, two Rayon workers. Both builds used the same working snapshot based on 4a243966a including existing local changes. The baseline excluded the editor changes. Runs were sequential with separate workspaces. Some compilation overlapped the dense baseline and a separate blind browser trial overlapped part of the final run. Treat small differences as noise. Native GPU drivers and physical input devices were not measured. The field layout follow-up below came after these timings.

For the heavier case, start a fresh server with an empty workspace and the same shell variables as above. Ordinary Estuary was cheaper than Switchback. Narrower widths on the same part generated a heavier workload without changing any kernel settings.

```sh
CHIPWISE_BENCH_CASE=docs/trials/fixtures/estuary CHIPWISE_BENCH_PHASES=first \
  CHIPWISE_BENCH_LOW=0.35 CHIPWISE_BENCH_HIGH=0.6 CHIPWISE_BENCH_TIMEOUT=480000 \
  node "$script" "$out/dense"
```

Each cell shows baseline → candidate for the first edit. Switchback and ordinary Estuary change 0.9 → 1.5 mm. The small pocket changes 0.8 → 1.2 mm.

| Case | Worst dispatch (ms) | Frame gap p95 / max (ms) | Camera drag (s) | Screenshot (s) |
|---|---:|---:|---:|---:|
| Small pocket | 126 → 1.6 | 181 / 297 → 120 / 126 | 0.48 → 0.46 | 0.71 → 0.47 |
| Switchback | 662 → 8.5 | 1005 / 1590 → 17 / 112 | 4.74 → 0.36 | 4.74 → 0.56 |
| Estuary | 45 → 7.5 | 1306 / 1709 → 17 / 140 | 2.22 → 0.56 | 2.23 → 0.57 |
| Dense Estuary | 53 → 3.2 | 3389 / 3749 → 17 / 147 | 11.68 → 0.39 | 7.19 → 0.60 |

| Case, seconds | Cold open | First changed path | Playable | Server plan complete | Browser published | Verified in browser |
|---|---:|---:|---:|---:|---:|---:|
| Small pocket | 2.19 → 2.43 | 0.45 → 0.31 | 1.17 → 0.62 | 0.72 → 0.75 | 0.79 → 0.77 | 1.21 → 1.07 |
| Switchback | 52.33 → 49.37 | 8.29 → 7.18 | 14.20 → 10.01 | 42.03 → 39.63 | 42.35 → 39.64 | 46.91 → 44.29 |
| Estuary | 40.99 → 37.45 | 5.22 → 4.40 | 11.09 → 6.29 | 33.19 → 29.00 | 33.37 → 29.01 | 35.38 → 31.32 |
| Dense Estuary | 83.79 → 85.29 | 13.40 → 8.80 | 23.54 → 10.90 | 65.82 → 58.41 | 67.46 → 58.48 | 72.26 → 64.92 |

### What blocked interaction

Switchback's edit response headers arrived 72 → 61 ms after starting the field action. The worst two-frame input bound was 1420 → 195 ms. Synchronous WebGL program queries accumulated 10.62 s → 17 ms over that edit. A separate Mac sample found long waits in uniform discovery and a program info query lasting 2.49 s. These waits include draining queued graphics work. Most coordinate-arrow setup was already guarded by scene identity. The evidence implicates repeated scene draws and resource churn, without isolating a shader compilation cost. I could reproduce multi-second stalls, but never the specific 30 s screenshot timeout under controlled load. A heavily loaded Mac also delayed browser automation before it reached the editor.

Removing idle animation and reusing overlays alone brought p95 to 17 ms, yet the camera drag still took 2.58 s. Hiding static paths isolated the remaining cost on software WebGL. The renderer now batches indexed quads in place of one instance per segment. It retains all segments, their order, tint, widths and shader. Dynamic simulation trails remain instanced. A fixed-camera Mac comparison produced byte-identical canvas PNGs. Static path buffers grow from about 32 bytes per segment to 152 with 16-bit indices or 164 with 32-bit indices, about 3.67 MB for 22,382 segments. Additional CPU copies and transient replacement buffers matter for very large jobs.

### Editing and reuse

- A disappearing stock pitch shifted rows by 2.8 px in the control and Estuary cases. A click one pixel inside the old row could hit its neighbor. The revised runs measured zero shift. A delayed PATCH also used to restore the previous value before the edit was acknowledged.
- On Switchback the second rougher published in 25.43 → 22.91 s. Restoring the first width with different downstream work took 27.45 → 24.67 s. Restoring the exact previous pair took 1.32 → 0.34 s. The rapid sequence published in 3.85 → 0.49 s with maximum dispatch 1425 → 0.8 ms. Revision 6 was superseded 9 ms after starting and returned at 13.4 ms. Revision 7 never started. Neither completed. The native cancellation token remains cooperative.
- Undo published in 39.97 → 36.97 s and redo in 0.57 → 0.34 s. Save took 1.19 → 0.05 s and warm reopen 3.09 → 3.24 s. The small pocket reopened in 1.85 → 2.54 s. Cold open and warm reopen still need work. The benchmark checks the reopened operations, targets, outcomes and times.
- Switchback's candidate spent 0.81 ms queued and 0.001 ms waiting for the part planner. The first native path took 6.98 s. The sixth arrived at 39.41 s. One downstream reuse check took 11.23 s (baseline 12.46 s). Replaying stock history and checking swept clearance remain significant even when an operation is reusable. Investigate these costs with the [composition study](../2026-12-13-planning-composition.md) before expanding reuse. Changing stock chronology to skip this work would require independent evidence of equivalence.
- Incremental playback can transfer more data. Dense Estuary's edit window saw 73 → 91 MB of responses. Empty playback samples on fast warm paths mean the sampling window closed early. Fresh CLI posts from the two saved mixed-width Switchback jobs matched byte for byte, 1,319,357 bytes, SHA-256 `e91ce19fbc7365f28b6bf22c90a870a6d2f0d92cc0b9fc9eab6fa649afd81cf5`. This checks one document and post configuration.

### Blind guide saddle trial

A fresh Sol medium operator worked from the [initial brief](../../trials/fixtures/guide-saddle/initial-brief.md) and [STEP](../../trials/fixtures/guide-saddle/part.step) through a screen-only driver. The [revision](../../trials/fixtures/guide-saddle/revision-brief.md) arrived after the first save. The operator switched operations without applying west first and saw the previous-path label. The old derived engagement remained visible until refresh. All four values persisted in the [reopened job](../../trials/fixtures/guide-saddle/job.chipwise.json). The authored diff contained just those four changes. West width/depth were 1.35/2 mm and south width/floor stock 1.05/0.35 mm. Calculated south bottom became −6.15 mm. The estimate changed from 31:00 to 22:49. The operator played to the end and exported a setup sheet and review-only program. The driver needed the downloaded filename relayed for reopen.

Tool selection during initial setup inserted mount and calculator controls above the feeds. Using old coordinates, the operator briefly put 150 in the spindle field, caught it and corrected it. The follow-up moves variable tool actions below the inputs. The [browser regression](../../../cam/workbench/tests/browser/pending-edit.browser.mjs) checks all four field positions before and after selection. The blind trial preceded that follow-up. Remaining friction included the save toast omitting the filename and a setup-sheet preview with no visible change in the driven tab. The job retains warnings about finish flank contact, vise grip and controller blending. No physical machining was attempted.

## Validation scope

TypeScript and 544 workbench tests passed on the working tree after the layout follow-up. The delayed-response and cutter-coordinate regressions passed locally. Two additional browser cases timed out on the loaded Mac, one waiting for Setup and one waiting for Pick on the part. Both passed against baseline and candidate on NixOS. Timings above come from the frozen comparison, separate from concurrent edits in the working tree.

The server review recorded 400 passes, 17 ignored and one failure including the remaining integration binaries run directly after Cargo stopped. The shared API test `adaptive_hole_and_entry_settings_edit_replan_and_reset` expected reuse after resetting `outsideOnly` and observed a new plan. It passed alone against the same binary. The reason for the cache miss remains unresolved. No assertion was relaxed. The three authored sample jobs, proof consistency and workspace import passed.

The [native edit comparison](../../../crates/chipwise/tests/interactive_edits.rs) passed on the frozen snapshot with `cargo test --profile quick -p chipwise --test interactive_edits`. Warm and fresh plans matched for motion, stock material and cutting history, and release checks. The separate dense two-setup test remained ignored by default.
