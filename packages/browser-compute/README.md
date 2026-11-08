# Browser compute boundary

Import `createComputeClient` from `./compute/client.js` in the built site. The
client accepts a project generation `stamp`, `project`, an explicitly resolved
`plan`, and either `analysis`/`mesh` or STEP `name`/`bytes`. For initial detection,
omit `project` and `plan`, then reconcile the generated candidates through the
project model. Every supplied project requires an explicitly resolved plan.

```js
const client = createComputeClient({ workerBudget: 2, onState: renderProgress });
const stamp = store.beginGeneration();
// resolvedPlan is exported by ./project/index.js. Bind current detection
// geometry to durable IDs; operationInputs includes the fresh setup-local mesh
// required by roughing and other mesh-based strategies.
const plan = resolvedPlan(store.document, { featureBindings, operationInputs, planMetadata,
  inputStamp: stamp });
const response = await client.compute({ stamp, project: store.document, plan,
  analysis, mesh, library });
store.acceptGeneration(response, { status: 'success', result: response.result });
```

Call `invalidate({ projectRevision, projectFingerprint })` synchronously for
every edit, undo/redo, part selection, or document reopen. It invalidates even an
identical fingerprint/revision. `cancel()` invalidates acceptance and terminates
executing workers. Both reject the retired promise with `AbortError`; stale
successes, errors and progress cannot update the current state. Generated data
is separate from the authoritative project and never writes authoring inputs.

Every worker message carries protocol version 1, request ID, project revision,
project fingerprint, and a unique task ID. Optional project ID, source hash and
document generation nonce are preserved. Rust additionally validates the exact
input stamp and signed task descriptor. An unavailable versioned engine fails
explicitly; an old automatic engine cannot silently ignore corrections.

Detection, planning, independent setup snapshots and assembly are separate
stages. All clients in the same browser realm share one global execution budget
(up to four workers, reserving one reported hardware thread). Tasks without
explicit independent stock declarations serialize. Each Rust task owns an
ordered operation/stock chain. Cross-task evolving-stock dependencies currently
fail explicitly because the engine cannot consume their predecessor stock.
Independent snapshots do not establish continuous stock verification through
physical re-fixturing; read the engine's preparation and export limitations.

Workers run ordinary single-thread WebAssembly instances. Independent tasks can
execute concurrently in different workers without SharedArrayBuffer or atomics.
`workerBudget: 1` uses the same engine/API as the reproducible single-worker
fallback. On a worker crash/decoding failure, the request restarts once with that
budget. Termination interrupts blocked synchronous WASM; a cancel message alone
would not. Progress counts task boundaries, never pretends to report work within
a blocked call. `result.mesh` retains extraction numbers for computation;
`result.geometry` contains transferable Float32 positions/normals and Uint32
indices for rendering. There is no computation cache with incomplete keys.

Focused tests: `nix develop -c node --test packages/browser-compute/test/*.test.js`.
The designated reviewer runs the full project suite once on the candidate.

Build real artifacts and serve with `scripts/serve-web.py`. From a browser on
that origin, run:

```js
await (await import('./compute/browser-proof.js')).runComputeProof()
```

The proof imports a real STEP part, creates explicit independent candidate
snapshots, compares generated artifacts at budgets one and two, records overlap
of synchronous real WASM `run_task` calls in distinct workers, tests termination
and replacement, and checks source-byte preservation. Its timing is functional
integration evidence, not a benchmark speedup claim. A fixture-only build
refuses this proof.

`runFixtureProof()` in the same module uses the single canonical
`samples/vise-plate.json` scene. It explicitly selects the 6 mm facing tool
before generation, requires a complete route with zero uncertain checks, and
checks both the clear inset feed and a deliberately colliding jaw crossing with
a fixture ID and witness. Diagnostic probes always refuse NC export. The
program reports whole-part remaining-material verification separately; the
fixture proof does not turn an unconfigured material check into a pass.

`getCurrentLinuxCNCPrograms(store)` from `export.js` returns exact accepted NC
strings only when their project and engine stamps are current and the engine's
LinuxCNC/mm export policy allows them. Edits, undo and reopen require a fresh
generation. Diagnostic probes never satisfy this export gate.
For a single browser download, `await getCurrentLinuxCNCExportBundle(store)`
returns `{filename,mimeType,bytes,sha256,entries,stamp}`. Its bounded ZIP_STORED
archive carries each exact `setup-N.ngc` and `report.json` together; it rechecks
the current accepted generation after packing and hashing.
`await getCurrentLinuxCNCExportReport(store)` produces its companion JSON with
current authoring inputs, canonical stamps, engine outcomes, check limitations,
and the SHA-256/UTF-8 byte count of each exact NC string. It omits viewer meshes
and rejects edits that happen while hashing.
For one download action, use the bundle helper above. Call
`await getCurrentLinuxCNCExportArtifacts(store)` when separate programs and report
are needed; it returns the matching `{programs, report}` pair after the same
final current-generation check.

`project-browser-proof.js` exports `runProjectProof()` for the actual detector
adapter, editable `ProjectStore`, current tool correction, generation acceptance,
save/reopen, undo, cancellation on edits and exact current LinuxCNC export. It
returns the saved authoring JSON and exported NC for independent inspection.
`runManualExitClearanceProof()` separately checks that an unknown exit bound on
a moved manual through-hole is refused, then explicitly supplies the sample's
nominal bound and regenerates it. A pass of the facing-tool workflow does not
establish a pass of this separate manual-hole guard.

`toolpath-geometry.js` adapts the upstream reference's actual posted-program
parser/sampling/transform. `buildAcceptedToolpathGeometry(result)` captures
typed model-coordinate segment buffers from an accepted program's restricted
LinuxCNC text and its accepted setup frame. It supports diagnostic checked
prefixes without granting export authority. Capture/cache those buffers once;
do not retransform old NC with an edited setup. The stricter convenience
`buildCurrentToolpathGeometry(store)` requires the current export gate.

`moveCodes` are posted G0/G1/G2/G3, not inferred source cut/link intent. Explicit
source operation ranges are used only when source and posted motion counts prove
one block per source motion; other ranges remain unattributed. Unencoded initial
and tool-change start poses produce declared gaps. Unsupported modes, malformed
arcs, excessive approximation/Float32 error, and byte/segment limits are refused.

The optional streaming build additionally supports bounded provisional paths
and retained native stock replay. Pass `options.simulation` only after detecting
the matching optional artifact; unavailable capture still returns ordinary
checked output. Capture uses one worker and globally reserved archive payload
memory. See [SIMULATION.md](SIMULATION.md) for exact cursor, transform, lifecycle
and check-scope semantics. The real-browser proof entry point is
`runStreamingSimulationProof()` in `stream-browser-proof.js`.
