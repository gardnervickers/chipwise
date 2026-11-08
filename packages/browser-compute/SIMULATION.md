# Actual simulation transport

The optional simulation API replays the checked nominal planning stream from
the same `StreamProducer` that posts the accepted program. It will not claim to
replay an independently imported NC file. Posting currently checks its emitted
restricted LinuxCNC representation against nominal motion within the declared
readback/chord tolerances; controller trajectories, macros and physical ATC
motion remain outside this identity.

The source artifact is one immutable task, including its stamp, task/input
fingerprints, source/part, stock, pose, fixtures, complete tool assemblies and
engine build. Stock-dependent operations stay in that task's ordered stock
chain. A separate setup has its own incoming stock snapshot; no continuous
physical stock transfer through re-fixturing is inferred.

## Existing engine work to reuse

- `StreamProducer::push_checked_motion` already emits the actual committed
  motion and transactional stock delta, plus independent check records.
- `StreamReceiver::accept` validates frame checksum, identity, sequence,
  continuity and old cell values before applying a delta.
- `StreamReceiver::preview_partial` evaluates the selected motion fraction
  against its exact starting stock. It supports a read-only partial sweep.
- `buffers::display_patch` and `display_overlay_patch` aggregate the actual
  height-field upper envelope into a bounded grid and round Float32 upward.
  This is conservative display geometry derived from simulated removal, not
  an opacity effect. It does not turn the height field into a general solid.
- Existing motion/fixture/stock/material reports carry witness information;
  unsupported or unconfigured check scopes must remain explicit.

## Correctness requirements

Assume a single writer for project intent, asynchronous worker responses,
possible worker loss, and edits/cancellation during generation or scrubbing.
Workers are application code; this boundary is not an adversarial-worker
security protocol.

Every archive and response must identify its exact task, generation stamp,
attempt and engine. Accepted complete output remains distinct from provisional
chunks and diagnostic motions. A query result for an old artifact, cursor or
project epoch must not replace the current playhead. Visibility preferences do
not alter computation, collision checks or export eligibility.

The archive must contain the exact committed frames and control/verification
records required for replay. A scrub query uses the native receiver and returns
the native cursor/pose plus bounded stock-display data. JavaScript must not
reimplement material removal or derive remaining stock from toolpath colouring.
Incomplete retention exposes its last replayable cursor; it cannot represent
the unretained remainder as checked or simulated.

Replay and checks must distinguish original stock, retained part geometry and
remaining simulated stock. A rapid-stock witness is not automatically a target
gouge witness. Target gouging/remaining material require configured native target
checks; `not_configured` remains unknown. A proposed-motion probe must be bound
to the selected archive cursor and whole tool assembly and never emits NC.

## Bounded implementation

The planner owns the native archive/query implementation; the progress sink
composes with that exact post observer. Bounds are 32 MiB per task, two archives
per retained worker and 64 MiB reserved across all clients in this JavaScript
realm. Retained worker count also stays within the shared CPU worker budget.
The native API reports actual retained payload bytes and incomplete retention.

An opt-in capture uses one dedicated compute worker so its archive
handles remain available after generation. Its queries use the existing global
CPU permits; idle archive retention consumes no CPU permit. Archive memory is
released on edit, cancellation, replacement or disposal. Default generation
and its bounded independent-worker fallback remain available.

```js
const client = createComputeClient({ onSimulation(event) { /* display only */ } });
const response = await client.compute({ ...currentResolvedInput,
  options: { simulation: { maxBytes: 32 * 1024 * 1024 }, preview: false } });
// Accept response through ProjectStore before displaying its generated data.
const task = response.simulation.tasks.find((value) => value.available);
if (task) {
  const stock = await client.seekSimulation(task.taskId, { completed: 0, fraction: 0 });
  const page = await client.simulationTimeline(task.taskId, 0, 256);
  // stock.stock.heights/lowerHeights are conservative Float64 upper/lower bounds.
  // stock.pose has the exact source tip/assembly; stock.setupTransform is captured.
}
client.releaseSimulation(); // Also released by invalidate/cancel/dispose/new compute.
```

`completed` counts committed retained motions; `fraction` applies a partial sweep
of the next motion against its actual starting stock. The last retained cursor
only accepts fraction zero. `probeSimulation(taskId, cursor, motion)` returns
separate stock-contact, fixture-scene and configured material-target diagnostics.
It never changes stock or authorizes export. Motion IDs in timeline/source poses
are exact decimal strings.

The transport validates native bindings against the actual task stamp, setup,
source/part, stock, task/result fingerprints, exact posted NC SHA256, archive
handle, job and worker attempt. A native query failure or mismatched response
retires that worker and releases the reservation. It never restarts a new WASM
instance with a previous instance's archive handle.

Display snapshots retain both native interval bounds. `cellEdgesX`/`cellEdgesY`
give exact world extents of the aggregated source-cell blocks; these blocks need
not have equal widths. Source grid spacing is `(stock.max-stock.min)/nativeGrid`,
not necessarily the requested `cellSizeMm`. Stock, poses and fixture geometry are
in setup millimetres; the original CAD mesh remains in model coordinates. Use the
captured transform once: `p_model = originModel + rotationᵀ * p_setup`.

The JavaScript controller coalesces scrub requests to one active and one latest
pending request, rejecting superseded promises. It validates received identities
and typed-buffer dimensions before publishing data. The frontend owns rendering
and controls; pure layer state only governs visibility.

For responsive operation scrubbing, `loadOperationTimeline(client, taskId)` from
`operation-timeline.js` fetches bounded pages once (256 frames per page, 8 MiB
display-data cap). It returns operation ranges and a synchronous
`sample({completed,fraction})` pose with the exact captured native tool assembly.
Its line/arc/helix equations follow camlib's source-curve position function,
including exact endpoint snapping and right-handed plane axes. This immediate
display calculation does not sweep stock or authorize export. Pair it with the
coalesced native stock request for the same cursor and show the stock's returned
cursor if it lags during dragging.

`cursorForOperation(id, progress)` uses motion-count progress, not physical time.
`cursorForNominalTime(seconds)` is available only when every retained duration
is known. At a committed operation boundary with fraction zero, the native
snapshot uses the previous motion's tool until the next motion begins; the
immediate sample also supplies `incomingOperationId`. It does not invent an ATC
trajectory. A captured timeline retains its original artifact stamp even after
an edit; the application must retire it with that accepted generation, just as
it retires captured posted-path geometry.

Motion IDs and stream counters remain decimal strings when they may exceed the
safe JavaScript integer range. Time is nominal feed/declared-rapid time, labelled
accordingly; unknown rapid speed or unmodeled dwell/ATC time is not invented.

## Availability and operational improvements

Bounded retention, query coalescing, checkpoints and optional replay regeneration
improve responsiveness and memory use. A worker trap invalidates its archive and
settles outstanding queries; it does not retroactively change an accepted
program's checks. Native receiver replay is preferred to a second JS binary
receiver because the existing code already validates the stock transactions.

An alternative is to retain exact frames in a separate replay worker or browser
storage and restore checkpoints on demand. That supports multiple compute
workers but adds ownership, storage and backpressure work. It is not necessary
for the first correct bounded archive API.

Acceptance requires an actual browser proof with original-versus-remaining stock
at multiple cursors, stable repeated/reverse seeks, tool/holder poses, a deliberate
rapid-stock collision witness, stale scrub rejection and a retention-cap failure.
No residual-stock or posted-file-replay claim is established before that proof.
The optional browser entry point is
`runStreamingSimulationProof()` from `compute/stream-browser-proof.js`; it also
checks first chunk arrival against the worker's actual synchronous WASM interval.
Native-only callback timing does not establish that browser delivery property.
