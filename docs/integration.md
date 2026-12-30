# Validation reference

A passing check describes a particular input and build. It cannot establish physical machining acceptance, controller blending or machine calibration.

## Run from the Mac

Use the [workstation runner](../scripts/workstation.py) from the checkout root. It needs Python 3, Git and SSH access to the NixOS workstation. The project shell and compiler run there. These examples run a focused Rust test, a new untracked Node test and the combined gate.

```sh
python3 scripts/workstation.py -- cargo test --locked --profile quick -p chipwise-finding
python3 scripts/workstation.py --add cam/workbench/tests/new.test.mjs -- node --test cam/workbench/tests/new.test.mjs
python3 scripts/workstation.py -- scripts/check.sh
```

Check your diff first. The snapshot includes tracked edits and deletions. Name each additional untracked file with `--add`. Keep credentials, saved jobs and unrelated files out of the snapshot. The runner verifies the revision and source manifest in an isolated directory before running the command. Record both with the result. It uses the local `origin/main` reference for comparisons and carries shallow history through the merge base.

The coordinator schedules one build at a time through the runner. The default two-hour limit includes time waiting for the lock. Set `--timeout SECONDS` before `--` to change it, up to six hours. Resolve SSH, capacity and source mismatches before retrying. Run the integrated suite once on the combined candidate.

Commands run from the snapshot root with standard input closed. Put environment overrides after `--` using `env`. Capture logs by redirecting output on the Mac. To keep a generated artifact, have the remote command copy it to a named directory under `~/.local/state/chipwise/` before it exits. The runner clears the source workspace on exit.

For [interactive trials](../cam/acceptance/trials/README.md#nixos-browser-setup), keep the server, browser tests and job storage on NixOS. To review in a Mac browser, forward the server's loopback port over SSH. Use the [review procedure](#workstation-cleanup) for a server that needs to outlive a check.

### Workstation prerequisites

The runner connects to `gvickers@nixos.local` with `~/.ssh/codex_ed25519` and a trusted SSH host key. It ignores the local SSH agent and user configuration. It needs the project tools, Nix and a user systemd session on NixOS.

The runner uses its own slot under `~/.cache/chipwise-workstation/`. It checks for 96 GiB free before a run. Under the lock, it discards its own Cargo target if it exceeds 64 GiB at either end of a run. A command can use more space while it runs. Leave other checkouts, running reviews and shared targets alone.

Seed the slot on first use and whenever a pin or patch changes.

1. In a clean checkout, run `nix develop -c python cam/scripts/fetch_camlib.py` to materialize and validate the STEP sources listed in [cam/upstream-sources.json](../cam/upstream-sources.json).
2. While the slot is idle, stage only those stamped directories in the workstation cache. Keep the basename of each `materialized_path` under `vendor-seeds/`. If transferring from macOS use `tar --no-xattrs --no-mac-metadata` to avoid extra files.
3. Run `python3 scripts/workstation.py -- true` from the Mac to check the new seeds before retiring the old copies. Resolve a stamp mismatch at the source. Never edit a stamp to bypass verification.

## Short feedback loop

The following commands run inside the workstation's project shell. Pass one after the runner's `--`. When working directly in a fresh NixOS checkout, enter `nix develop` and run `python cam/scripts/fetch_camlib.py` once. Choose a focused check that observes the failure.

```sh
cargo test --locked --profile quick -p chipwise --test coupon --test slicer_client
node --test cam/workbench/tests/machining-target.test.mjs
tsc -p cam/workbench
python scripts/check_crate_layers.py
```

Run focused Workbench browser tests from the Mac using the workstation runner.

```sh
python3 scripts/workstation.py -- node scripts/workbench-browser.mjs cam/workbench/tests/browser/geometry-workflows.browser.mjs cam/workbench/tests/browser/machine-openings.browser.mjs
```

The runner builds the locked quick server, installs the Lab's locked dependencies from the workstation's npm cache, and runs the requested files serially. It checks Chromium and WebGL against a fresh loopback server with a disposable workspace and empty Shop. A failed, skipped, or empty test file makes the run fail. Use `--timeout SECONDS` after the script name to adjust its 900-second run limit. To select a Chromium executable, put `env CHROMIUM_PATH=/absolute/path/to/chromium` after the workstation runner's `--` and before `node`. Include any untracked inputs with `--add`.

For [Lab replay](../cam/lab/README.md#browser-checks), generate cases from the current registry. Use a control capture on the same hardware and browser for pixel comparisons. Check that playback changes the scene even when the reference images match.

## Integrated evidence

Run `scripts/check.sh` in the project shell on the combined source tree. It covers native builds, Rust tests, Python, packaging, workbench unit tests, type checking and the fast CAM comparison. Report the selected tiers and exceptions. Browser interaction tests and physical cutting are separate.

| Evidence | Coverage |
| --- | --- |
| [Layer checker](../scripts/check_crate_layers.py) | Compares Cargo dependencies with [declared layers](../crates/layers.toml). |
| [Ratchets](../scripts/ratchets.py) | Detects changes in counts of restricted patterns, including concrete stock types and settings literals. |
| [Preflight](../scripts/preflight.py) | Selects checks by changed paths. A scoped pass covers only the checks selected for that change. |
| [Rust tests](../scripts/rust_tests.py) | The gate excludes the [slow list](../scripts/slow-tests.txt). Slow and all tiers also cover [release oracles](../scripts/release-oracles.txt). |
| [Suite rules](../scripts/suite_rules.py) | Defines timing budgets, enforcement flags and slow-list limits. A reported duration can exceed a budget while enforcement is disabled. |
| [CAM metrics](../cam/acceptance/metrics/README.md) | Measures geometric and motion properties against defined cases. Results depend on resolution and tolerances. |

The default check reports Rust tests over 5 seconds and flags those over 60 seconds. Its 300-second suite budget excludes Rust test compilation. Both the 60-second limit and the suite budget are advisory by default. The [suite rules](../scripts/suite_rules.py) describe how to enforce them on a quiet host.

On an isolated test host, set `CHIPWISE_TEST_JOBS` explicitly to select the number of concurrent nextest processes. Without it, the gate uses `RUST_TEST_THREADS`, which can also affect ordinary Rust test binaries. `RAYON_NUM_THREADS` controls parallel work inside each nextest process. `CARGO_BUILD_JOBS` controls compilation, and `CHIPWISE_ACCEPTANCE_THREADS` controls the separate fast CAM comparison. Size these for both CPU and available memory, and report the settings with suite timings.

## Workstation cleanup

An SSH disconnect can leave a workbench holding several GiB even when the CPU is idle. Check available memory, disk space and active builds before dispatch. Give each trial a private workspace. Save jobs and evidence worth keeping under `~/.local/state/chipwise/` or copy them back before retiring scratch.

For a temporary NixOS review, choose an unused port and a lifetime that covers the review. This example runs in the foreground with a two-hour backstop. Set `server` to the absolute executable path, `workspace` to the private job directory and `port` to the chosen port. Keep the printed unit name for teardown.

```sh
unit="chipwise-review-$(date +%s)-$$"
printf '%s\n' "$unit"
systemd-run --user --pipe --wait --collect --unit="$unit" \
  --property=RuntimeMaxSec=2h --property=KillMode=control-group \
  --working-directory="$PWD" "$server" serve --host 127.0.0.1 \
  --port "$port" --workspace "$workspace"
```

Finish early with `systemctl --user stop "$unit"` from another shell using the recorded name. Confirm the port is free and the saved job reopens before removing a disposable copy. A test harness that starts its own server should stop and reap the child on success, cancellation and failure. Verify ownership and inactivity before removing private build output. Preserve other sessions, dirty checkouts, active review windows and shared caches.

### Mac exceptions

Use a local build only for a macOS-specific check or an explicit request. Both project development shells default to `CARGO_INCREMENTAL=0` on Darwin. An explicit environment setting wins. Cargo run outside the shells can still create incremental output. Even with incremental builds off, each profile retains compiled libraries and executables.

Set `CARGO_TARGET_DIR` to a dedicated directory from `mktemp -d` for the exception. Use that directory for the whole check, including retries. Save the small result, release any process using the target, remove only that run's output and check free space with `df -h .`. Never copy a local target into a source snapshot or use `path:.` to load a worktree flake.
