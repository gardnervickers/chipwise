# Validation reference

A passing check describes a particular input and build. It cannot establish physical machining acceptance, controller blending or machine calibration.

## Short feedback loop

From a fresh checkout, enter `nix develop` and run `python cam/scripts/fetch_camlib.py` once. Choose a focused check that observes the failure.

```sh
cargo test --locked --profile quick -p chipwise --test coupon --test slicer_client
node --test cam/workbench/tests/machining-target.test.mjs
tsc -p cam/workbench
python scripts/check_crate_layers.py
```

A Node unit test cannot catch a clipped control or a shader issue. For live tests use an isolated server, workspace and compatible browser with Playwright installed. Set `CHIPWISE_WB_URL` to the server origin and `CHROMIUM_PATH` to the executable. Confirm the tests actually ran. Some browser tests skip when the server is absent.

```sh
node --test --test-concurrency=1 cam/workbench/tests/browser/geometry-workflows.browser.mjs cam/workbench/tests/browser/machine-openings.browser.mjs
node --test cam/workbench/tests/browser/path-view.browser.mjs cam/workbench/tests/browser/stock-view.browser.mjs
```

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

For remote builds, use a separate source directory and verify its commit or source manifest. An existing build cache speeds compilation. A passing test against an older checkout cannot validate pending edits. Cargo's `quick` and `ci` profiles have separate build products.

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
