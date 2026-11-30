# WP-06 brief: engine switch and preview plumbing

Read `cam/design/multiaxis/cam-library-plan.md` sections 5.3, 8 (rules for
every package), 8A.3, 8A.4 and the WP-06 row in 8A.7, and
`cam/design/multiaxis/conventions.md`. This brief narrows them.

## Goal

Per-operation engine choice (`camlib` default, `next`) in the job model, a
server API that plans one operation with `next` and returns its canonical
toolpath, gates and a comparison with camlib, and marked extension points in
the workbench. It lands with `next` offering no operation kinds, so nothing a
user does today changes.

## Owned paths

- `crates/chipwise-cam`: only a new `src/engine*` module (or `src/engine/`)
  and the smallest hooks elsewhere in the crate needed to read and persist the
  choice. No change to camlib planning behaviour.
- `crates/chipwise-cam-server/src/next*` (new files), plus a route
  registration line or two in `api.rs`/`lib.rs`.
- `cam/web-next/next/` (new files), plus marked extension-point hooks in
  shared workbench files.
- Tests for the above, and this brief.

Do not touch `cam/web-next/lab/`, `crates/chipwise-cam-server/src/lab.rs`,
`crates/chipwise-camcheck`, `crates/chipwise-camcore`, `crates/chipwise-contact`,
`scripts/`, `cam/acceptance/`, or any library or strategy crate. Other
packages are editing them now (WP-07 adds a Lab route to `api.rs` and a hook
in `views.js`; keep your edits to those two files minimal so the merge is
trivial).

## Requirements

1. **Model.** An `Engine` enum (`Camlib`, `Next`), serialized as `"camlib"`
   and `"next"`. Stored per operation and optionally for the whole job. The
   effective engine of an operation is its own choice, else the job choice,
   else `camlib`. Persist it the way other per-operation user choices persist
   today (look at how `overrides` round-trip through the job file, undo/redo
   and the plan cache) so it survives save/reload and undo. Old job files
   without the field load unchanged and plan byte-identically.
2. **Registry.** A `NextRegistry` (or similar) in `chipwise-cam` mapping
   operation kind to a planner. The planner trait takes what a strategy will
   need (operation, setup, stock, part, tool, machine data from the existing
   job) and returns a `chipwise_toolpath` canonical toolpath or a typed
   error. The production registry is empty. Strategy packages will register
   into it later (WP-50 increments), so make adding one a single, obvious
   line. Keep the trait object-safe and deterministic.
3. **Planning behaviour.** If an operation's effective engine is `next` and
   the registry has its kind, the operation is planned by `next`. If not, it
   is planned by camlib exactly as today and the operation reports that
   `next` is unavailable for that kind (a readout or status note, not an
   error and not a refusal). Selecting `next` for a whole job must therefore
   be harmless today. Do not try to post or simulate `next` output through
   camlib's motion path yet if that would require library changes; if wiring
   `next` toolpaths into Simulate/Post needs lowering or post work that is not
   on main, stop at the API in point 4 and document the gap in the module
   docs.
4. **Server API** (in `src/next*`):
   - `GET /api/next/kinds` lists kinds the registry supports (empty today).
   - `PATCH` on the existing op edit path, or a new `PUT
     /api/jobs/{id}/ops/{op}/engine` and `PUT /api/jobs/{id}/engine`, sets the
     choice. Pick whichever matches the existing API style; undoable.
   - `POST /api/jobs/{id}/ops/{op}/next/plan` plans that one operation with
     `next` and returns the canonical toolpath JSON, the standard gates from
     `chipwise-camcheck` when they can be computed (else an explicit
     `gates: null` with a reason), and a comparison block with camlib's
     figures for the same operation (cycle time, cutting length, point count
     at minimum; leftover/gouge/collision numbers when available). Unsupported
     kinds return a clear 4xx JSON error naming the kind.
   - Respect the dependency layers (`scripts/check_crate_layers.py`):
     app crates may depend on `chipwise-camcheck` and library crates.
5. **Workbench.** In `cam/web-next/next/`, an engine selector for the
   operation inspector that appears only for kinds in `/api/next/kinds`
   (so it is invisible today), a job-level engine setting, and a compare
   panel stub that calls the plan endpoint. Hook it into the shared files at
   clearly commented extension points (`// next-engine extension point`).
   With an empty registry the workbench must look and behave exactly as
   before.
6. **Tests.**
   - Rust: engine resolution precedence; old job files plan identically
     (compare against an existing fixture or by planning a sample with and
     without the field); setting `next` on a kind with no planner falls back
     to camlib with the note; a test-only planner registered for one kind is
     used and its toolpath validates with the `chipwise-toolpath` validator;
     the server endpoints (kinds, set engine, plan unsupported kind 4xx, plan
     with the test planner returns toolpath/gates/comparison); undo restores
     the previous engine.
   - Web: a focused node test of the selector logic (visible only when kind
     is supported) in the style of the existing `cam/web-next/tests`.
   - Run focused tests only (`cargo test -p chipwise-cam`,
     `-p chipwise-cam-server`, the new web test, the layer checker,
     `cargo clippy` on the touched crates, `cargo fmt`). Do not run
     `scripts/check.sh`; the reviewer will. Never regenerate fixtures.

## Conventions

Follow `conventions.md`: deterministic output, no panics on bad input,
typed errors, no `unsafe`. Run tools through `nix develop`. Commit in small
logical commits with clear messages on the current branch. Do not push.
When done, summarise what you built, anything you deferred (especially point
3), and the exact test commands you ran with results.
