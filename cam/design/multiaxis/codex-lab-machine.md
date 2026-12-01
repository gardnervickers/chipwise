# Brief: machine-motion replay in the Lab

Context: the Lab (`cam/web-next/lab/`, README there, server side
`crates/chipwise-cam-server/src/lab.rs`, static export in
`chipwise-camcheck lab`) replays only part-frame poses: the part sits still
and the tool tilts. For 4- and 5-axis programs (the blade benchmark, the
rotary coupons, WP-30's indexed four-flat and housing) we need to see what
the machine does: rotary tables turning, the part and fixture moving with
them, linear axes, and where rewinds and repositions happen. Read the Lab
README, `lab.rs`, `chipwise-kinematics` (profiles in `profiles/*.json`,
lowering output, forward kinematics, the synthetic spindle-nose envelope
added by WP-30) and how the workbench simulation plays lowered programs, if
it does.

## Goals

1. **Data.** For each case with a lowered program, export per-move machine
   joints (X Y Z and rotaries, unwrapped), the time base, and the machine's
   kinematic chain and body geometry (table, rotary carriers, spindle nose,
   simple boxes or meshes from the profile) in the Lab data contract, live and
   static, behind a Lab `schema_version` bump that keeps old data loading.
   Mark repositions, rewinds and tool changes.
2. **Scene.** A "Machine view" toggle next to the current part view: the
   fixed spindle and tool, the table and rotary carriers moving by forward
   kinematics, the part, stock volume and fixture riding on the table, the
   path drawn in the moving part frame. Scrubbing and play stay in sync with
   the existing timeline. Show joint readouts (X Y Z A B C) and highlight
   limit proximity and rewinds. Part view stays the default and unchanged.
3. **Correctness.** In a browser test, at sampled times the tool tip
   computed in machine view (forward kinematics of the exported joints) maps
   back to the part-frame pose within tolerance on `xyza-table`,
   `xyzac-table-table` and a head/table profile; repositions show the table
   turning with the tool retracted.
4. **Performance.** The blade case scrubs smoothly (state the frame budget
   and measured frame time under the Lab test Chrome in
   `/nix/store/dqzn64123p2qvidnx0wspr0z96rc407a-google-chrome-156.0.8078.79/bin/google-chrome-stable`
   with `CHROMIUM_SINGLE_PROCESS=1`).
5. **Screenshots / GIF.** Capture machine view on the blade and on the
   four-flat block (if WP-30 is on main by then; otherwise a rotary coupon)
   into `/tmp/chipwise-lab-machine/` for the reviewer.

## Constraints

Keep library changes small and additive (other threads edit camcore and the
simulator). Lab pixel baselines must stay stable for part view.

## Process

Branch `lab-machine` in this worktree. Commit with `robo-git commit` in
steps. Focused tests, `npm run lab` where relevant, and
`nix develop /home/gvickers/src/github.com/gardnervickers/chipwise -c
scripts/check.sh --fast` with `CARGO_BUILD_JOBS=8` and
`CARGO_TARGET_DIR=$PWD/target`. Do not run the full suite; do not push.
Finish with a `## Status` section in this brief.

## Status

Lab schema v2 exports timed, unwrapped machine joints, the generic profile's
kinematic chain and display bodies, tool changes, repositions and rewinds.
Live and static case bundles matched byte for byte on the three replay cases.
Part view remains the default and loads schema v1. All nine legacy part-view
scene frames matched exactly, and all three panel captures passed the existing
pixel tolerance.

Chrome checked `xyza-table`, `xyzac-table-table` and `xyzbc-head-table`. The
largest sampled tip difference from canonical replay was 0.0000032 mm against
a 0.025 mm tolerance. The head/table pocket test verified retract, table turn
and head tilt at clearance, and synchronized playheads when switching views.
The Rust Lab checks passed deterministic export and a greater-than-180° rewind
that paused the canonical stock clock.

The blade frame budget was 16.7 ms at 60 Hz. With Chrome 156, single-process
SwiftShader and progressive stock active, the final benchmark used 120
sampled frames per pass. CPU submission measured 1.4 ms median and 7.9 ms p95.
WebGL completion measured 1.4 ms median and 11.0 ms p95. Animation-frame
intervals were 33.4 ms median and 66.7 ms p95, short of the 60 Hz presentation
target. Scrubbing and playback use a half-resolution canvas and restore full
resolution on pause.

The reviewer captures and `summary.json` are in
`/tmp/chipwise-lab-machine/machine/`. The two captures are `turbine-blade.png`
and `helical-coupon.png`. The helical coupon is the fallback because the
checked remote `main` still predates WP-30. The display uses schematic machine
bodies from the bundled profiles and coupon mountings selected by the Lab.

The focused Rust Lab tests, Lab logic test, `npm run lab`, and
`npm run lab -- --machine` passed. The requested `scripts/check.sh --fast`
run passed with zero failing acceptance baseline changes. It used the project
Nix shell, eight Cargo jobs and this worktree's `target` directory, with
`CHIPWISE_ENFORCE_PLAN_BUDGET` unset.
