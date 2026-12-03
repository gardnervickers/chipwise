# arm64 capture dumps

Raw (unhashed, unsummarised) captured value for one target_resolution case,
for diffing against the same dump on x86_64.

- Commit: cfb207b5 (claude/capture-stable)
- Arch: arm64 (aarch64-apple-darwin, macOS 27.0.1), Rust via the project Nix shell
- Case: mold/top/default/top-flat_finish-c4c5dd7eb1aa8c2b
- File: xplat/arm64/mold-flat_finish-c4c5.json, serde_json::to_string_pretty of the
  geometry value passed to stable_json::record, full precision
- Command: temporary local hook in crates/chipwise-cam/tests/support/target_resolution.rs
  (Capture::record writes the geometry for that case to $XPLAT_DUMP; not committed), then
  XPLAT_DUMP=<file> CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 nix develop -c \
    cargo test --locked --profile ci -p chipwise-cam --lib -- target_resolution_matches_the_golden

## Failing rows at cfb207b5 on arm64 (sum and absSum out of tolerance, +8.9386 each)

target_resolution_matches_the_golden (4 rows, 8 places):

    mold/top/default/top-flat_finish-c4c5dd7eb1aa8c2b
    mold/top/flat_finish/empty
    mold/top/flat_finish/planar-up-faces
    mold/top/flat_finish/retarget/top-flat_finish-c4c5dd7eb1aa8c2b

cutting_matches_the_golden (6 rows, 12 places):

    mold/top/acetal/generic-mill/default/top-flat_finish-c4c5dd7eb1aa8c2b
    mold/top/acetal/tormach_770/default/top-flat_finish-c4c5dd7eb1aa8c2b
    mold/top/aluminum/generic-mill/default/top-flat_finish-c4c5dd7eb1aa8c2b
    mold/top/aluminum/tormach_770/default/top-flat_finish-c4c5dd7eb1aa8c2b
    mold/top/steel_1018/generic-mill/default/top-flat_finish-c4c5dd7eb1aa8c2b
    mold/top/steel_1018/tormach_770/default/top-flat_finish-c4c5dd7eb1aa8c2b
