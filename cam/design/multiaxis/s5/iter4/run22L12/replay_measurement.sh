#!/usr/bin/env bash
set -euo pipefail

root=$PWD
artifacts=$root/cam/design/multiaxis/s5/iter4/run22L12
scratch=/tmp/s5-run22L12
project=$HOME/src/github.com/gardnervickers/chipwise
mkdir -p "$scratch"
build_source=$(mktemp -d "$scratch/source.XXXXXX")
git archive bcea9cdd cam/spikes/s5-front | tar -x -C "$build_source"
git -C "$build_source" apply "$artifacts/measurement.patch"
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=4
export CARGO_TARGET_DIR="$scratch/target"
nix develop "$project" -c cargo build --offline --release -j 8 \
    --manifest-path "$build_source/cam/spikes/s5-front/Cargo.toml"

for sample in mold manifold; do
    source="$root/target/s5/$sample"
    output="$scratch/measure/$sample"
    mkdir -p "$output/plan"
    timeout --kill-after=15s 2700 env -i "PATH=$PATH" CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=4 \
        S5_LEVEL_TRACK=1 S5_LEVEL_FAMILY=auto S5_LEVEL_BRIDGES=1 S5_LINK_CHOICE=1 \
        S5_TRACE_CUT_COVERAGE=1 S5_MEASURE_WALL_APPROACH=1 "S5_POST_MODEL=$source/posted-model.json" \
        "$scratch/target/release/s5" plan "$source" "$output/plan" --fronts wavefront >"$output/plan.log" 2>&1
done
python3 "$artifacts/collect_approaches.py"
