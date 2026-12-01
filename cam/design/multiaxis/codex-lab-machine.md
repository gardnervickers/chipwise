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
