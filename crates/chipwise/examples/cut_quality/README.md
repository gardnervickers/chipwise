# Offline cut review

Run in the project shell from the repository root. Supply the original STEP and either a native job or a saved workbench draft. A JSON envelope with a `draft` member also works. Use a separate output directory per run.

```sh
cargo run --locked --profile ci -p chipwise --example cut_quality -- \
  cam/samples/shaft.step cam/samples/shaft.job.json /tmp/shaft-review
cargo test --locked --profile ci -p chipwise --example cut_quality
```

Open `quality.html` locally. It contains its own data and works offline. Pick a setup, expand a group, and click a time to inspect the operation, NC line, tool, model position and measurement. The slider visits decoded moves. XY, XZ and YZ project just that operation. The amber highlight spans the contributing moves, including the rest of a partially sampled line. White marks the witness. Curves and moving-axis segments have endpoints in the data but no straight substitute on the plot.

The example replans with **this checkout** and calls `Engine::verify` on the ordered setups. It evaluates the default post request with no saved acceptances and writes no NC. Compare program identities before comparing a report to a previous export. The review has no role in any hold or release. The report skips setups with fallback motion, broken stock transfer, a sampled or continuous stock contact, or unresolved continuous clearance. The `skip` field explains the exclusion in every output mode. The existing `stock_collisions` count covers sampled contacts only. See [continuous replay](../../../../docs/continuous-replay.md). Other held programs may have usable posted motion. The report shows their decision.

## Time in cut and direction changes

The optional timeline feeds a [standalone motion review](../../../../cam/acceptance/trials/README.md#offline-motion-review).
The exporter records posted tool-tip positions and first material removal. All
judgment, threshold choices and summaries live in the trial script. This mode
writes `timeline.json` instead of generating the HTML report.

For continuous comparisons, `--benchmark` writes compact `benchmark.json`
evidence and omits the move rows and HTML. The
[benchmark workflow](../../../../docs/benchmarks.md#posted-toolpath-quality)
records this evidence across saved jobs and compares it with a reviewed baseline.

## Reading the evidence

`quality.json` mirrors the embedded data. For each setup, `events` are ordered by elapsed duration and `finish` by volume. The page groups intervals by category and operation, then ranks groups by summed duration. These are review priorities. Several observations may overlap, and elapsed time is not a savings estimate.

- `first`, `last` and `witness` index the setup's `moves` array from zero. Displayed move numbers start at one. `line` is the one-based NC source line. `op` indexes the setup's `ops` table with resolved settings and operation IDs. Distances and locations use model millimetres. Times are seconds on that setup's decoded motion clock, including its acceleration profile when available.
- `mm3` comes from replay's first-removal volumes averaged over the three dexel grids. Repeated source lines have no per-move attribution. `ReplayEngagement` queries the active cutter's leading surface against material present immediately before contact at each probe. The analysis covers fixed-axis, lateral, linear movements marked Cut. It uses 72 sectors, axial spacing set to the coarsest replay pitch and one midpoint per interval of at most 1 mm or a quarter diameter, whichever is smaller. A 200 million point budget is allocated per setup in program order before parallel sampling. Missing probes and unsupported motions retain a coverage reason.
- **No measured removal** needs zero attributed volume and no sampled contact. A shallow cut may evade both measurements. **Low removal** needs positive volume per length below 15% of the distance-weighted upper median for that facing or roughing operation and tool. Only lines with positive volume and resolved contact contribute to the reference. The contact-uncertain group preserves low positive removal when no contact was resolved or some samples relied on unresolved rings. Every low-removal witness with resolved contact uses its peak sampled width.
- **Wide contact** needs positive removal on the source line and two consecutive resolved width samples above the effective target plus a screening margin of one grid pitch and π × diameter / 72. The target is the resolved radial engagement percentage of the tool diameter. A straight-wall equivalent can differ from true local width. The margin is a heuristic. A peak alone establishes neither overload nor a planning error.
- **Between cuts** measures fixed-axis linear travel between consecutive cuts with the same operation and tool, retaining retract count and a direct distance for reference. Clearance, climb direction and fixture constraints can require the entire trip. Travel and removal groups require at least half a second and one diameter of travel.
- **Final stock near finish faces** uses the final replay's native region query. Only Flat Finish or 2D Contour operations in that setup with resolved faces and both allowances participate. Included voxels must be nearest to one of those faces and exceed replay tolerance plus the largest allowance plus one grid pitch. Groups smaller than eight voxels are suppressed. The end-of-setup witness is a stock location. A partial selection, reach constraint or intentional boundary can explain it. Shared faces may appear under several operations.

The checked-in tests use a known slot volume, repeat and partial-width returns, a retract loop, shared line numbers, disagreement between volume and contact, a selected floor with two remaining strips, and a posted STEP job. They exercise the kernel and the report only.
