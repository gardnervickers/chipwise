# Brief: delete the old CAM planning engine

Gardner decided on 2026-11-30 to delete the camlib-backed planning engine now,
before any new strategy exists. The app will not be able to produce toolpaths
until WP-21 (2D profiling) and WP-25 (3D adaptive) land, and that is accepted.
This replaces WP-51's "retire one operation at a time" path and D10 in
`cam/design/multiaxis/cam-library-plan.md`.

Read first: `cam/design/multiaxis/cam-library-plan.md` (sections 1 decisions,
5.14, 8, 8A, the WP-06/WP-50/WP-51 rows), `cam/design/multiaxis/conventions.md`,
`cam/design/multiaxis/codex-wp06.md`, `AGENTS.md`, `crates/layers.toml`.

## Goal

After this change no workspace crate depends on `camlib`, and the app runs on
the new library only:

- The job model, setups, stock, fixtures/workholding, tool/machine library
  (`chipwise-tools`), feeds (`chipwise-feeds`, camcore feeds bridge), STEP
  import and part analysis (`specify-core`, `chipwise-part-insight`), setup
  sheets (`chipwise-report`), the simulator and verifier
  (`chipwise-sim`, `chipwise-gcode`, `chipwise-stockview`, `chipwise-camcheck`)
  and the web UI shell keep working.
- Operations are still created, edited, reordered, suggested from features,
  persisted and undone exactly as before. Each operation is planned by the
  `NextRegistry` from WP-06. The production registry is empty, so every
  operation reports a clear, non-error "no strategy available yet for <kind>"
  status and the job has an empty program.
- The app never crashes or shows a broken view because a program is empty:
  toolpath view, Simulate, Verify, Post and the setup sheet each show an
  explicit "no toolpaths yet: no strategies are available" state. Post
  refuses with a clear message rather than writing an empty file.

## What to remove

1. **The engine switch from WP-06.** Remove the `Engine` enum (`camlib`/`next`),
   per-operation and job-level engine choice, the engine-set endpoints and the
   workbench engine selector. Old job files that contain an `engine` field
   must still load (ignore the field). Keep `NextRegistry` as the only
   planner, `GET /api/next/kinds`, and `POST /api/jobs/{id}/ops/{op}/next/plan`
   (drop its camlib comparison block). Make the registry the planning path the
   rest of the app uses: the per-setup program is a list of canonical
   `chipwise_toolpath` toolpaths in operation order.
2. **camlib planning in `chipwise-cam`.** Everything that calls camlib to
   generate, compact, verify or residual-check motion: `execution*`,
   `plan*` operation geometry and outside profile, camlib parts of
   `verification`, `fixture_planning`, `operation_patterns`,
   `operation_chamfer`, `finish_scope`, `persisted_plan`, `planner_cache`,
   `strategy.rs`, and anything else whose only purpose is feeding camlib.
   Keep job-model and policy code that the UI or future strategies use
   (operation kinds, targets, settings, feature coverage, order, metadata,
   problems, cutting/feeds resolution, catalogs, fixtures model). When a
   module mixes both, keep the model half. Prefer deleting over stubbing.
3. **camlib's motion type as the program format.** Replace `camlib::motion`
   in `chipwise-cam-server` (`geometry`, `presentation`, `output`,
   `simulation`) with canonical toolpaths: draw toolpaths from
   `chipwise_toolpath`, simulate by lowering with `chipwise-kinematics`
   (profile `xyz` for today's 3-axis machines) and replaying with
   `chipwise-sim`'s lowered path, post with the TCP post in `chipwise-post`.
   Where wiring a piece is large and only exercised by toolpaths that cannot
   exist yet, it is acceptable to return the empty-program state, but say so
   in module docs and the final summary.
4. **The legacy Motion post in `chipwise-post`** (`linuxcnc.rs`,
   `linuxcnc/*`, `Program`/`Machine` over `camlib::motion`, the
   `legacy_xyz_post_output_hash...` pinned test and `tests/linuxcnc.rs`,
   `tests/facing.ngc`). Before deleting, list every capability the legacy
   post has that the TCP post lacks for a 3-axis LinuxCNC machine (for
   example tapping, drill-cycle compaction, G28 before M6, coolant modes,
   limit rounding, arc-to-chord lowering, line maps, setup headers) and
   record the list as a gaps section in `crates/chipwise-post/README.md` or
   the plan doc. Adapt the WP-16 "existing XYZ output is byte-identical" test
   into a snapshot of TCP-post output for a 3-axis canonical facing toolpath.
5. **`chipwise-toolpath`'s `camlib` feature**, `camlib_import*`,
   `tests/camlib_bracket.rs` and `tests/fixtures/camlib/`.
6. **Old-engine tests**: `crates/chipwise-cam/tests/*` that plan with camlib
   (trial_*, persona_*, adaptive_compaction, program_structure, native,
   threads, operations, ... as applicable). Keep or rewrite tests that check
   job model, settings, operation edits, fixtures and workholding without
   planning. Server tests that assert planned toolpaths become tests of the
   empty-program state.
7. **Feeds bridge comparison (WP-17).** `crates/chipwise-cam/tests/feeds_bridge.rs`
   compares camcore's feeds bridge with feeds the old engine attached to
   planned motion. Rework it to compare against `chipwise_cam::cutting`
   resolution for the same operation, tool, material and engagement inputs
   without planning; if that is not meaningful, move a fixed-input fixture
   test into `chipwise-camcore` and delete this one. Say which you did.
8. **Build and packaging.** Remove camlib from the workspace build, the
   `[profile.test.package.camlib]` entry, the root `Cargo.toml` exclude list
   if no longer needed, `Cargo.lock` entries (via cargo), and the
   `check.py`/`pyproject.toml`/`MANIFEST.in` references that exist only for
   camlib. Keep `cam/scripts/fetch_camlib.py`, `cam/upstream-sources.json`
   and `cam/patches/camlib-*.patch`: they still fetch `specify-core`/quiddity
   (needed for STEP), and the camlib entry is the pinned port source for
   WP-21/WP-22 and the S2 spike in `cam/spikes/s2-adaptive`. Mark the camlib
   entry as "port source only, not built" in the script output or docs.
   Remove now-unused third-party dependencies from crate manifests.
9. **Web UI.** Remove UI for camlib-only concepts (strategy pickers that only
   select camlib strategies, compaction and similar knobs) only where they
   would otherwise be dead. Add the empty states above. Keep the shell,
   setup, operations list/inspector, tools, feeds, simulator and verifier
   views, setup sheet links.

## Docs

Update `README.md`, `cam/API.md`, `crates/chipwise-cam/WORKHOLDING.md` if it
describes camlib planning, and `cam/design/multiaxis/cam-library-plan.md`:
decision D10 and section 5.14 now say camlib was removed on 2026-11-30 with
no differential oracle; WP-50/WP-51 rows are superseded by this change; the
port source for WP-21/WP-22 is upstream camlib at the commit pinned in
`cam/upstream-sources.json` plus the patches, fetched by
`cam/scripts/fetch_camlib.py`. Keep a short list in the plan of which camlib
modules WP-21 and WP-22 port (planar offset, pocket, contour, holes, entry,
facing, adaptive front) with their upstream paths. Remove claims that main
keeps "today's camlib-backed workflow working". Don't rewrite history
sections; mark them superseded.

## Rules

- Follow `conventions.md` and `AGENTS.md`. Respect `crates/layers.toml` and
  `scripts/check_crate_layers.py`.
- Run tools through `nix develop`. Run focused tests only: `cargo build
  --workspace --release --locked`, `cargo test --release` for each touched
  crate, `cargo clippy --workspace`, `cargo fmt --check`, the layer checker,
  `node --test` for touched web tests, `python -m pytest -q` if Python
  packaging changed. Do not run `scripts/check.sh`; the reviewer will.
  Never regenerate feeds fixtures (they are platform-dependent on Linux).
- `grep -rn camlib crates/ cam/web-next/` must only hit comments that
  attribute ported code or explain history.
- Commit in small logical commits on the current branch (engine switch
  collapse; server program format; chipwise-cam deletion; post; toolpath;
  tests; build; docs). Do not push.
- Finish with a summary: what was deleted (line counts), what was kept and
  why, every place that now returns the empty-program state, the legacy post
  gap list, the feeds bridge decision, and the exact test commands with
  results.
