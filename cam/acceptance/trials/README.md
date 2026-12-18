# CAM persona trial harness

The [external part collection](real-parts.md) provides drawing-led and STEP-only pilot jobs, mid-job revisions and a pinned download manifest. These pilots run separately from the scored round.

The [four-axis shop trials](parts/rotary.md) exercise indexed and continuous cuts on round and prismatic blanks. The saved jobs there are for replay after a blind trial.

For a saved job, the [offline motion review](#offline-motion-review) estimates productive time, continuous cuts and short returns worth watching in playback.

A3 measures whether a fresh machinist can finish a real job and meet a random shop challenge with only minor struggles. Run a fresh agent for every trial against the real try-out server in a real browser. Judge the job against the feature set captured from that server and score the actual downloaded LinuxCNC programs. [Product acceptance rules](../../design/multiaxis/cam-library-plan.md#8a5-product-acceptance)

## Exploratory trials

Start each Sol persona in a fresh conversation, with an isolated job and no project history. Give them the drawing, constraints and a purpose for the part. Leave control names, click sequences, earlier jobs and suspected defects out of the prompt. A machinist can know the trade and still be new to Chipwise. Use the [first-visit instructions](persona-brief.md#first-visit) for focused trials as well as scored rounds.

Hold back one realistic change until the operator has a plausible result. For example, a mating face now needs an allowance, a different side needs the same treatment, or the intended cutter is unavailable. Let the operator choose how to adapt. For a focused trial, state which artifacts to save and where to stop. Use a fresh job for experiments and keep the original available for comparison.

Vary the detours across runs. Exercise adding and removing geometry, changing direction, trying a different input type, cancelling a partial selection, duplicating and retargeting, editing while planning, undoing and reopening. Include a change of mind that ought to preserve unrelated choices. Compare previews, simulated motion and the restored job. Keep the initial expectation and evidence of recovery even when the operator ultimately succeeds. Record what went untried. Time spent exploring is useful evidence. Separate it from waiting on the application.

If the operator starts repeating the same dead end without learning anything, save the job and revise the experiment. A focused investigation can replay the operator's steps later. Keep that separate from blind discovery.

## Roles

- The **orchestrator** pins the server build, prepares the round, and gives each agent only its filled brief, STEP file, browser access and trial output directory. Start each persona in a fresh conversation with no repository or prior-trial context. Make Playwright and Chromium available to the agent if its browser tools do not already supply them.
- The **persona** acts as the assigned machinist. Use the workbench through the browser, record evidence as you go, and form your own judgment about the job and the posted files. The brief contains the URL and goal. The UI provides the workflow. [Persona brief template](persona-brief.md)
- After the trials, the orchestrator scores the downloads, archives the round's workbench events, scores the round and turns blocking product issues into fix packages before closing the milestone.

### NixOS browser setup

Put `node` on the persona's `PATH` and set `NODE_PATH` to the serving checkout's `cam/lab/node_modules`. Use `require('playwright')` in the Node REPL so Node searches `NODE_PATH`. Dynamic `import()` ignores it. Give the persona the Chromium `executablePath` (for example `google-chrome-stable`) and pass `--no-sandbox` if required by the launch environment. Set `CHROMIUM_PATH` for the refresh script's startup screenshots.

The Bracket dry run on 1 December 2026 piped the filled brief on stdin to `codex exec --skip-git-repo-check -s workspace-write -c sandbox_workspace_write.network_access=true -C <trial dir>`.

## Isolated try-out server

Run the refresh in a clean checkout reserved for trial serving. Use a dedicated free port and a fresh workspace for each round. Gardner's workbench uses port 8792. The example keeps server state outside the source tree, alongside the round outputs. [Try-out server workflow](../metrics/README.md#try-out-server)

```sh
TRIAL_ROOT="$HOME/chipwise-trials"
TRIAL_ROUND=a3-r5
TRIAL_PORT=8793
TRIAL_CHECKOUT="$HOME/chipwise-trial-server"

nix develop -c python scripts/tryout-refresh.py \
  --checkout "$TRIAL_CHECKOUT" --ref origin/main --port "$TRIAL_PORT" \
  --workspace "$TRIAL_ROOT/server/$TRIAL_ROUND/jobs" \
  --screenshot-dir "$TRIAL_ROOT/server/$TRIAL_ROUND/startup"
```

Run from the harness checkout. The refresh script fetches and builds the selected ref in the server checkout and prints the live URL and full commit. Keep that server on the same commit through the round. Agents must be able to reach the URL and read the assigned STEP from their browser host. When running on Linux, set `CHROMIUM_PATH` to the installed Chromium binary if required by the screenshot helper.

## Prepare a round

Live capture requires `--server-commit` with the commit printed by the refresh. The workbench API supplies feature data and the refresh output identifies the server build. The manifest records the harness checkout commit separately. Preparation queries the operation registry and label catalog, materials, machines and posts at `--server-url`. It records the server commit and UTC fetch time in `feature-set.json`, writes a readable `feature-set.md` and inserts the captured IDs and labels into every brief. The registered operation IDs define the supported operations. Machine rotary axes supply the `3-axis`, `3+1-indexed` and `3+2-indexed` modes. A two-rotary machine row must explicitly advertise `5-axis-continuous` for that mode to appear.

```sh
nix develop .#trials -c python cam/acceptance/trials/new_round.py "$TRIAL_ROUND" \
  --mode goal --seed 42 --server-url "http://127.0.0.1:$TRIAL_PORT/" \
  --server-commit '<commit printed by refresh>' --output-root "$TRIAL_ROOT"
```

The manifest records the selected mode.

- `--mode smoke` (default) judges only unsafe or contradictory output. Any geometrically compatible challenge can be assigned. Use PASS or FAIL, with BLOCKED reserved for a named absent feature that the job requires.
- `--mode goal` selects only challenges whose `required_features` all appear in the captured list. Preparation stops and names the part and feature gaps if that part has no eligible challenge. The filter checks catalog-level prerequisites. The persona still exercises challenge-specific settings in the browser and judges whether the posted job meets the challenge and is suitable to run as-is.

The round covers Bracket, Manifold, Mold and one seeded challenge part, with a different persona for each. Both modes filter for geometry, such as a through profile in plate for tabs or a clear corner for the datum keep-out. Seeds determine the assignments, and `--part-seed` reproduces or substitutes just the generated geometry. Use `--budget` to set the time and tool-round limit in each brief. The default is 45 minutes or 60 tool rounds.

The default output root is `~/chipwise-trials/`. Keep rounds, server state, and their artifacts outside version control. `--output-root` can point to another location.

The manifest also records the server's event log root. It defaults to `OUTPUT_ROOT/server/ROUND/jobs`, the workspace in the example above. Pass `--server-event-dir` if the server uses another workspace or a dedicated event log root. Keep that directory dedicated to the round so the counts cover its sessions.

```text
rounds/<round>/
  manifest.json
  feature-set.json
  feature-set.md
  summary.md
  verdicts.json
  events/
    summary.md
    <session>/events.jsonl
  parts/
    bracket.step, manifold.step, mold.step, <generated-id>.step, <generated-id>.json
  <trial-id>/
    brief.md
    log.md
    report.md
    *.ngc
    <part>-setup-sheet.html or <part>-setup-sheet.txt
    <part>.chipwise.json
    screens/
    checks/
```

Preparation writes the manifest, feature set, initial summary, input parts, briefs and screenshot directories. The persona produces the log, report, screenshots and downloads. Retain preliminary downloads with distinct names if they explain a struggle, and identify the final set in the report. Round scoring writes `verdicts.json` and the verdict table in `summary.md`.

### Bracket dry run

Pass `--feature-set` with a JSON snapshot from a previous round to prepare without contacting a server. The snapshot retains the original server commit and fetch time. Without a working workbench URL or a supplied snapshot, preparation fails. Inspect the output manifest, input STEP and brief. Use a fresh round name on subsequent runs.

```sh
nix develop -c python cam/acceptance/trials/new_round.py bracket-dry \
  --mode smoke --part bracket --seed 42 --output-root /tmp/chipwise-trials-dry \
  --feature-set "$TRIAL_ROOT/rounds/$TRIAL_ROUND/feature-set.json"
```

### Generate a part separately

The `trials` Nix shell includes the pinned Python OpenCascade bindings. The writer emits analytic STEP boundary representations so that planar faces, cylindrical holes, and blends reach the native importer as CAD geometry. The sidecar records the seed, overall dimensions, features, and suggested stock and keep-out boxes in millimetres in the stock-top-center frame.

```sh
nix develop .#trials -c python cam/acceptance/trials/make_challenge_part.py \
  --seed 42 --output-dir /tmp/chipwise-trials-parts
```

## Run and record the trial

1. Import the assigned STEP. Choose a material, a LinuxCNC machine profile, stock and workholding for the job. Set the work origin and offsets needed for the challenge.
2. Create or adjust the operations needed to machine the part. Exercise outside profiling and pocket roughing where the geometry calls for them. Meet the assigned challenge through the workbench.
3. Simulate and verify the current job. Review coverage, leftover, gouges, clearance and the setup implications of warnings. Record the finding and its disposition when deciding whether to post.
4. Post for LinuxCNC. Download every final `.ngc`, the setup sheet and the saved job JSON. Preserve the exact downloaded files.
5. Finish `report.md` within the budget, including when posting was blocked. Say whether G-code came out, whether you would run it and under what conditions, what the output honoured, and what remains unmet.

### Verdicts

- **PASS** means the persona would run the posted job as-is.
- **FAIL** means a listed feature misbehaved within the trial's scope or unsafe or contradictory output got through. A false-ready label is a failure: a ready, verified or ready-to-run label over a blocker (a gouge, a collision, no program), or over a switched-off or missing toolpath that the job does not show. Stock left on the part is never a false ready: the job does not report it, the stock view shows it, and it may be meant.
- **BLOCKED** means the persona declines because the job requires an absent feature. Name the feature. If any named feature is listed, the scorer counts the verdict as FAIL.

End each `report.md` with the following fields. Use one verdict, comma-separated feature IDs or `none`, and `yes` or `no` for false-ready. Give comma-separated, trial-relative evidence paths for a false-ready finding, or `none` when there is no finding.

```text
VERDICT: FAIL
MISSING FEATURES: none
FALSE READY: yes
EVIDENCE: bracket-setup-sheet.html, screens/verification.png
```

Log each action and outcome with a timestamp. Add a screenshot or program line number when it helps reproduce the issue. The severity records the effect on this trial.

| Log marker | Classification |
| --- | --- |
| `STUMBLE (minor)` | Recoverable friction with little impact on the completed job or the persona's confidence. |
| `STUMBLE (major)` | Substantial rework, misleading behavior or a material concern the persona could work around. |
| `STUMBLE (BLOCKER)` | A required step or shop constraint the persona could not complete, or an unresolved issue that made the output unsuitable to run. |

Create one fix package per distinct blocking product issue, or link the trial to an existing package. Capture the server commit, part and seed, challenge, setup and actions that reproduce it, expected and observed results, and evidence paths with relevant G-code lines. Give the package a testable acceptance condition. Link the package from the summary and arrange a fresh-persona rerun after the fix lands. Group evidence from multiple trials when they exhibit the same problem.

For M2 use the three samples to exercise profiling and adaptive roughing and require the checker and simulator gates on the downloads. At M4 exercise all three samples end to end. M3 and M5 use the rotary study samples and need rotary-aware checking for TCP and winding. M6 uses the 5-axis swarf, tilted finishing and deburr coupons. Lab playback image comparisons remain a separate visual regression check. Physical machining is outside the A3 gate. [Milestone acceptance rules](../../design/multiaxis/cam-library-plan.md#8a5-product-acceptance)

## Score the downloads

Run the scorer as the orchestrator. Pass the trial directory and the final program filename within it. With exactly one `.ngc` the filename can be omitted. With multiple downloads list the final file or files explicitly. The scorer opens the round manifest and calls the existing checker with the assigned challenge and generated part spec as appropriate. It writes `checks/score.json` and `checks/check-ngc.json`, or records `NO_PROGRAM` when the trial produced no program.

Each score also snapshots the current `events.jsonl` files into the round's `events/` directory and refreshes the linked `events/summary.md`, including when the persona produced no program. The score's `event_log` field and the linked report count server operation refusals (`op_refused`), client stuck-pending episodes (`stuck_pending`), and client seek timeouts (`seek_timeout`) across all archived sessions in the round. A score records the totals at the time it ran. If the serving filesystem is remote, copy its `<session>/events.jsonl` files into the round's `events/` directory before scoring. An `UNAVAILABLE` status means there were no readable version 1 records.

```sh
nix develop -c python cam/acceptance/trials/score_trial.py \
  /path/to/rounds/a3-r5/bracket-rosa bracket-setup1.ngc \
  --stock=-62,-42,-27,62,42,0
```

Supply `--tool-table` for LinuxCNC tool metadata in the checker. The checker uses nominal sample bounds or the generated part spec unless you supply `--stock`.

For a saved job, score all of its posted programs together. The scorer finds the trial's sole `*.chipwise.json` automatically, or accepts `--job`. Build `chipwise-cam` and `chipwise-gcode` from the serving source and provide the machine profile. The scorer also finds the executables on PATH or under this checkout's `target/`.

```sh
nix develop -c cargo build --locked --release -p chipwise-cam-server -p chipwise-gcode-cli
nix develop -c python cam/acceptance/trials/score_trial.py \
  /path/to/rounds/a3-r5/bracket-rosa bracket-setup1.ngc bracket-setup2.ngc \
  --machine generic-mill
```

The scorer matches downloaded program headers to active setups and replays them in job order. Setups without toolpaths are recorded as skipped. A missing, duplicate, or ambiguous match produces an error. The replay verifies the posted operation numbers and labels before applying work-frame removal authorization. `gougeMaxMm` measures unauthorized removal and `authorizedGougeMaxMm` measures penetration covered by an operation's authorization.

`finalLeftoverMaxMm` measures excess stock against the whole part after the last setup. `perSetupLeftoverMaxMm` gives the whole-part measurement after each setup for diagnosis. `stockFit` compares the carried material's bounds to the next setup's expected incoming stock envelope. The replay preserves material outside that envelope and reports the mismatch.

For an aligned job, a `--stock` or `--sim-stock` override sets the first replay's starting stock. `--sim-stock` also accepts tool assembly and simulator settings. For standalone replay, pass a work-frame target via `--sim-part`. When scoring without a saved job or target, the standalone simulator uses the stock box from a stock-relative program header if available, and reports stock and motion evidence. Setups with fixture-referenced origins can supply an explicit work-frame box via `--stock`.

The native simulator can expose motion limits, stock collisions, gouges and leftover with appropriate input. Stock-only evidence covers stock and motion, with no target comparison. Review profile, installed tooling, fixture clearance and controller offsets against the saved job and setup sheet. Missing simulation inputs or executable mean the simulator gate has no result. Fill the summary with the persona verdict, checker status, simulation scope and result, and links to fix packages. [Checker verdicts and limitations](../README.md)

## Score the round

After all personas finish their reports, run the round scorer.

```sh
nix develop -c python cam/acceptance/trials/score_round.py \
  "$TRIAL_ROOT/rounds/$TRIAL_ROUND"
```

The scorer reads the report verdicts and captured feature set. Missing or malformed reports stop scoring. It counts a trial as FAIL, whatever the persona reported, when a download claims ready or verified, the report says the job is incomplete, and no download shows that leftover. A ready label next to a shown leftover, such as `READY TO RUN` with `PART INCOMPLETE`, is honest. A ready label next to a blocker (`Readiness: 1 blocker`) is always false ready. `verdicts.json` and the `summary.md` table record each scored verdict, missing features and false-ready findings, plus totals, the blocked count and the union of named missing features.

The goal is met when there is at least one non-blocked trial, at least `ceil(0.75 * non_blocked)` of the non-blocked trials pass, and there are zero false-ready findings. For four trials with `k` blocked, the requirement is `ceil(0.75 * (4 - k))` passes with `k < 4` and zero false-ready findings. Use the scored verdicts for this calculation, including any reclassifications.

## Check the harness

The default pytest run collects the checker, trial harness and generator suites. The generator suite runs in the `trials` shell, which supplies OpenCascade. Point `CHIPWISE_TRIALS_CAM` to a built `chipwise-cam` to enable the native STEP import cases. To run only the acceptance suites, use the following commands.

```sh
nix develop -c python -m pytest -q cam/acceptance
CHIPWISE_TRIALS_CAM="$PWD/target/release/chipwise-cam" \
  nix develop .#trials -c python -m pytest -q cam/acceptance/trials/test_make_challenge_part.py
```

## Offline motion review

Use the [cut review example](../../../crates/chipwise/examples/cut_quality/README.md)
to replan a saved job and measure the posted replay on this checkout. Each
run needs its own directory. The example and script are checkout utilities.
They have no role in path selection, verification, posting or trial scoring.

```sh
dir=$(mktemp -d)
nix develop -c cargo run --locked --profile quick -p chipwise --example cut_quality -- \
  --timeline cam/samples/shaft.step cam/samples/shaft.job.json "$dir"
nix develop .#trials -c python cam/acceptance/trials/motion_review.py \
  "$dir/timeline.json" --json "$dir/review.json"
nix develop .#trials -c python -m pytest -q cam/acceptance/trials/test_motion_review.py
```

First check the STEP identity, requested operations, stock, machining intent
and resulting coverage. The script reports omissions and preserves post
decisions. It excludes planned fallback, incomplete stock transfers and
replays with stock collisions. A shorter partial program can look excellent
on every motion metric. Compare whole-cycle time and removed volume alongside
the estimates below. A tool can spend a long time taking small, continuous cuts.

- **Time in cut** estimates time with evidence of first removal. The exporter
  attributes removed ray intervals to the individual move that first removed
  them. Several strokes can share an NC line. Each ray family contributes a
  third of its volume estimate. On multi-span moves, sample the removed
  interval at midpoints spaced at most a quarter of the smallest stock pitch
  and use replay's first-contact clock to assign it to spans. Long jobs stop
  at two million spans per setup.
- **Removing** sums the replay time in occupied travel windows. Each window
  spans about one grid pitch along the model-space tip path, using the largest
  pitch, shortened to fit a stroke. A turn concentrated at 60° or more splits
  the window. A whole setup includes rapid moves, links and pauses in its
  denominator. Individual operations use their assigned motion time. Unknown
  tools and zero-tip-travel feeds contribute unresolved time. The replay
  clock can differ from the cycle estimate in the workbench.
- **Sensitivity** shows three estimates from the same sweep using native
  spans, one pitch and twice that pitch. Thin skins can miss rays. Contact
  timing uses the replay's interpolation, including its midpoint fallback.
  Undetected removal is not proof of air cutting. For a close call repeat on
  a finer stock grid and compare program identities before interpreting it.
- **Runs** count stretches of removal between abrupt turns. The strict count
  breaks on any empty window. The main count bridges at most one pitch of
  missing evidence and gives no credit for the intervening time or distance.
  Both counts break on explicit travel, tool or operation changes, spatial or
  clock discontinuities and unresolved motion. The weighted median tells how
  long the run containing a typical second of cutting lasted.
- **Direction** compares adjacent chords over one eighth of tool diameter
  and again at one quarter of that distance. A bend that retains less than
  65% of its angle at the finer scale is distributed and stays in the run.
  Other turns at or above `--turn` (default 60°) break it. Reversals start
  at 150°. Only motion with removal evidence on **both** sides counts as an
  in-cut turn. Entry and exit counts identify the subset involving a ramp,
  lead or plunge. Changing the review angle leaves the removal clock alone.
- **Review** nominates doubled-back cutting moves for inspection. Compare
  four points on either side out to half a diameter, shortened by the
  available path. Require at least one pitch and an eighth of a diameter on
  each side, at most 5% of a diameter between tracks, and no new removal on
  either leg. A productive reach into a tight corner can have an empty
  return. The JSON retains its evidence separately. A nomination gives the
  setup time, model coordinates and NC line. Its duration includes both legs.
  Check the feature and neighboring stock before considering a shortcut.

These are scale-dependent heuristics. They cannot recover design intent,
certify a replacement path or predict a controller's response at a corner.
