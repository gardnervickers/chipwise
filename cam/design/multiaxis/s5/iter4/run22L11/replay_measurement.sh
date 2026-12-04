#!/usr/bin/env bash
set -euo pipefail
scratch=${1:-/tmp/s5-run22L11}
reference=$(realpath "${2:-/tmp/s5-run22L10/tracker-on/tracker}")
binary=${3:-"$scratch/s5-probes"}
for sample in mold manifold; do
    source="$PWD/target/s5/$sample"
    dir="$scratch/$sample"
    mkdir -p "$dir/plan" "$dir/replay"
    printf '%s Planning %s\n' "$(date -Is)" "$sample"
    timeout --kill-after=15s 3600 env -i "PATH=$PATH" CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=4 \
        S5_LEVEL_TRACK=1 S5_LEVEL_FAMILY=auto S5_LEVEL_BRIDGES=1 S5_LINK_CHOICE=1 S5_TRACE_CUT_COVERAGE=1 \
        S5_TRACE_LEVEL_GEOMETRY=1 S5_TRACE_LEVEL_CAUSES=1 "S5_POST_MODEL=$source/posted-model.json" \
        "$binary" plan "$source" "$dir/plan" --fronts wavefront >"$dir/plan.log" 2>&1
    touch "$dir/plan/complete"
    # Evaluate the exact paths used for the published run22L10 residue totals.
    for path in "$reference/$sample/plan-1"/level-*-after.json; do
        ln -sf "$path" "$dir/replay/"
    done
    ln -sf "$reference/$sample/replay/after-camcheck.json" "$dir/replay/"
    printf '%s Replaying frozen %s\n' "$(date -Is)" "$sample"
    timeout --kill-after=15s 1200 env -i "PATH=$PATH" CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=4 \
        S5_SLIVER_GATES=1 S5_TRACE_LEVEL_GEOMETRY=1 "$binary" compare "$source" "$dir/replay" --residue-data \
        >"$dir/replay.log" 2>&1
    touch "$dir/replay/complete"
done
