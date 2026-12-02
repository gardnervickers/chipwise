# CAM persona trial harness

A3 measures whether a fresh machinist can finish a real job and meet a random shop challenge with only minor struggles. Run a fresh agent for every trial against the real try-out server in a real browser. Score the actual downloaded LinuxCNC programs. [Product acceptance rules](../../design/multiaxis/cam-library-plan.md#8a5-product-acceptance)

## Roles

- The **orchestrator** pins the server build, prepares the round, and gives each agent only its filled brief, STEP file, browser access and trial output directory. Start each persona in a fresh conversation with no repository or prior-trial context. Make Playwright and Chromium available to the agent if its browser tools do not already supply them. On NixOS, set `NODE_PATH` to the serving checkout's `cam/web-next/node_modules` so `require('playwright')` resolves in the Node REPL (a dynamic `import()` ignores `NODE_PATH`), put `node` on the persona's `PATH`, and tell the agent the Chromium `executablePath` (for example `google-chrome-stable`) with `--no-sandbox`. The Bracket dry run on 1 December 2026 ran a Codex persona with `codex exec --skip-git-repo-check -s workspace-write -c sandbox_workspace_write.network_access=true -C <trial dir>`, piping the filled brief on stdin. Set `CHROMIUM_PATH` for the refresh script's startup screenshots.
- The **persona** acts as the assigned machinist. Use the workbench through the browser, record evidence as you go, and form your own judgment about the job and the posted files. The brief contains the URL and goal. The UI provides the workflow. [Persona brief template](persona-brief.md)
- After the trial, the orchestrator scores the downloads, archives the round's workbench events, fills the round summary table, and turns blocking struggles into fix packages before closing the milestone.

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

Pass the commit shown by the refresh as `--server-commit`. The manifest records the harness checkout commit separately. If the server commit is unknown, the field is null. The script selects one compatible challenge per part and four different personas. The recorded seed determines the choices. Use `--part-seed` to reproduce or substitute just the generated geometry.

```sh
nix develop .#trials -c python cam/acceptance/trials/new_round.py "$TRIAL_ROUND" \
  --seed 42 --server-url "http://127.0.0.1:$TRIAL_PORT/" \
  --server-commit '<commit printed by refresh>' --output-root "$TRIAL_ROOT"
```

The round covers Bracket, Manifold, Mold and one seeded challenge part. Challenge selection filters for what each part can express, such as a through profile in plate for tabs or a clear corner for the datum keep-out. A single-part preparation uses the same assignment for that part as a full round with the same seeds. Use `--budget` to set the time and tool-round limit in each brief. The default is 45 minutes or 60 tool rounds.

The default output root is `~/chipwise-trials/`. Keep rounds, server state, and their artifacts outside version control. `--output-root` can point to another location.

The manifest also records the server's event log root. It defaults to `OUTPUT_ROOT/server/ROUND/jobs`, the workspace in the example above. Pass `--server-event-dir` if the server uses another workspace or a dedicated event log root. Keep that directory dedicated to the round so the counts cover its sessions.

```text
rounds/<round>/
  manifest.json
  summary.md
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

The harness prepares the manifest, table, input parts, briefs, and screenshot directories. The persona produces the log, report, screenshots and downloads. Retain preliminary downloads with distinct names if they explain a struggle, and identify the final set in the report.

### Bracket dry run

This prepares and renders one brief without contacting a server or launching a persona. Inspect the output manifest, input STEP and brief. Use a fresh round name on subsequent runs.

```sh
nix develop -c python cam/acceptance/trials/new_round.py bracket-dry \
  --part bracket --seed 42 --output-root /tmp/chipwise-trials-dry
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

Log each action and outcome with a timestamp. Add a screenshot or program line number when it helps reproduce the issue. The severity records the effect on this trial.

| Log marker | Classification |
| --- | --- |
| `STUMBLE (minor)` | Recoverable friction with little impact on the completed job or the persona's confidence. |
| `STUMBLE (major)` | Substantial rework, misleading behavior or a material concern the persona could work around. |
| `STUMBLE (BLOCKER)` | A required step or shop constraint the persona could not complete, or an unresolved issue that made the output unsuitable to run. |

Create one fix package per distinct blocking behavior, or link the trial to an existing package. Capture the server commit, part and seed, challenge, setup and actions that reproduce it, expected and observed results, and evidence paths with relevant G-code lines. Give the package a testable acceptance condition. Link the package from the summary and arrange a fresh-persona rerun after the fix lands. Group evidence from multiple trials when they exhibit the same problem.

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

`finalLeftoverMaxMm` measures excess stock against the whole part after the last setup. When the last setup has an automatic flip cleanup scope, `finalLeftoverInScopeMaxMm` measures that scope and its excess can fail the replay. `perSetupLeftoverMaxMm` gives the whole-part measurement after each setup for diagnosis. `stockFit` compares the carried material's bounds to the next setup's expected incoming stock envelope. The replay preserves material outside that envelope and reports the mismatch.

For an aligned job, a `--stock` or `--sim-stock` override sets the first replay's starting stock. `--sim-stock` also accepts tool assembly and simulator settings. For standalone replay, pass a work-frame target via `--sim-part`. When scoring without a saved job or target, the standalone simulator uses the stock box from a stock-relative program header if available, and reports stock and motion evidence. Setups with fixture-referenced origins can supply an explicit work-frame box via `--stock`.

The native simulator can expose motion limits, stock collisions, gouges and leftover with appropriate input. Stock-only evidence covers stock and motion, with no target comparison. Review profile, installed tooling, fixture clearance and controller offsets against the saved job and setup sheet. Missing simulation inputs or executable mean the simulator gate has no result. Fill the summary with the persona verdict, checker status, simulation scope and result, and links to fix packages. [Checker verdicts and limitations](../README.md)

## Check the harness

The standard shell runs the checker and preparation tests. The trials shell adds generator tests. Point `CHIPWISE_TRIALS_CAM` to a built `chipwise-cam` to enable the native STEP import cases.

```sh
nix develop -c python -m pytest -q cam/acceptance
CHIPWISE_TRIALS_CAM="$PWD/target/release/chipwise-cam" \
  nix develop .#trials -c python -m pytest -q cam/acceptance/trials/test_make_challenge_part.py
```
