# Run 22s measurement method

Coverage divides the cleared reachable area by the initial reachable area on the independent R/64 section lattice. The evaluator accounts for stock, protected material and the cutter-reachable envelope. Checkpoints use the pass tags for planner output and the evaluator’s measured pass ranges for the untagged kernel. The metrics table includes sliver maxima after a pass and final sliver count and area. The pass table preserves every checkpoint and the cleanup attribution. [Metrics](metrics.csv) · [Pass checkpoints](passes.csv) · [Refusals](refusals.csv)

For each coupon, the planner and stepper receive the same frozen NixOS run 20w input. The synthetic dump has an empty kernel path. The coupon adapter reconstructs its planar regions and calls the production `Adaptive::generate` with the supplied cutter, stepover, depth and aim. It uses the production roughing tolerance and the recorded legal centre domain. Only the evaluator input receives the resulting kernel path. Transfers between disconnected kernel pieces use a modeled retraction and rapid at one tool radius above coupon top. The coupon rows report a synthetic exact-stop block model with 3,000 mm/min cutting feed, 714 mm/min entry feed, 300 mm/s axis limits and 1,000 mm/s² axis acceleration. These timings omit post rounding and production operation-level links. [Coupon adapter](kernel_coupon.rs)

The sample plans use the actual chronological prefix through the selected depth and the matching posted stock model. The production camcheck replays each prefix with empty after-path placeholders for the unmeasured suffix. The current and stepper exact-stop columns use its target-level cutting, fed-link and rapid buckets. The frozen kernel column uses the underlying production operation at that level. Quoted blended cut seconds use the evaluator’s cut bucket. Blended non-cut seconds add link and rapid buckets. The cleanup exact-stop column estimates individual replayed chords under the same feed rates. [Production camcheck](../../../../../../crates/chipwise-cam/src/engine/roughing/tests/section_dump.rs)

The plan column takes the minimum exported level time from three runs configured with `RAYON_NUM_THREADS=4`. The command clocks in the CSV retain their original scope. The current sample archive covers the full operation and the stepper commands cover the prefix through the measured level. The current comparator uses the run 21p exports from `401b85c8`. Missing coupon repeats were regenerated with the archived binary. Coupon kernel timing surrounds the adaptive pattern call. Real sample kernel timing uses the production dump test’s isolated level timer. All three four-worker dumps of each target level reproduced the frozen kernel poses exactly. The CSV separates total planner checks from the stepper’s local heading evaluations and certificates. Kernel production evaluation counts are unavailable. [Current planner archive](../run21p/timings.tsv) · [Kernel timing receipt](kernel-reference-timings.json)

The replay counts raw geometric slivers. Planner gap receipts contain locations, areas and reasons. They lack exact masks, so no evaluator sliver or cleanup count is subtracted as engagement-limited by location alone.

## Reproduction

From the front worktree, build the standalone S5 binary with the project shell and eight build jobs.

```sh
CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 nix develop ~/src/github.com/gardnervickers/chipwise -c \
    cargo build --release --offline -j 8 --manifest-path cam/spikes/s5-front/Cargo.toml
```

Build the optional synthetic kernel adapter against the production release dependencies. Use a fresh target directory if several release libraries share a crate name.

```sh
CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 nix develop ~/src/github.com/gardnervickers/chipwise -c \
    cargo build --release --offline -j 8 -p chipwise-ops-prismatic -p chipwise-cam
nix develop ~/src/github.com/gardnervickers/chipwise -c \
    bash cam/design/multiaxis/s5/iter4/run22s/build-kernel.sh /tmp/s5-run22s/kernel-coupon
```

Run `measure.py` with `prepare`, `current`, `stepper`, `replay-current`, `replay-stepper` and `report`, in that order. The default gate stage selects all coupon variants and Bracket L3. Use `--stage remaining` for Bracket L5 and Mold L11 after the coverage check and `--stage all` for the final report. The command accepts an explicit candidate binary, baseline archive, frozen coupon archive and production camcheck executable. It supplies four Rayon workers and eight Rust test threads. The sample camcheck itself uses its fixed single-thread reference. [Measurement driver](measure.py)

To regenerate the isolated kernel plan times, use a scratch copy of the production dump test and change its local Rayon pool from the fixed one worker to the value of `RAYON_NUM_THREADS`. Build the release `chipwise-cam` library tests, then run only `s5_section_dump --ignored --nocapture` three times per sample with `RAYON_NUM_THREADS=4` and a fresh scratch `CARGO_TARGET_DIR` for each dump. Extract `kernel_level_ms` from the target levels, verify `kernel_threads=4` and compare each entire `before_path` to the frozen reference. `measure.py report` reads the checked receipt via `--kernel-reference-timings`.
