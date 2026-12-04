#!/usr/bin/env bash
set -euo pipefail

scratch=${1:-/tmp/s5-run22L11}
reference=$(realpath "${2:-/tmp/s5-run22L10/tracker-on/tracker}")
binary=${3:-"$scratch/s5-wallfin"}

for arm in tracker wavefront; do
    flags=()
    if [[ $arm == tracker ]]; then
        flags=(S5_LEVEL_TRACK=1 S5_LEVEL_FAMILY=auto S5_LEVEL_BRIDGES=1)
    fi
    for sample in mold manifold; do
        source="$PWD/target/s5/$sample"
        dir="$scratch/wallfin/$arm/$sample"
        mkdir -p "$dir/plan" "$dir/replay" "$dir/scope"
        if [[ ! -f "$dir/plan/complete" ]]; then
            printf '%s Planning the offline %s arm for %s\n' "$(date -Is)" "$arm" "$sample"
            timeout --kill-after=15s 3600 env -i "PATH=$PATH" CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=4 \
                "S5_OFFLINE_WALL_PREFIX=$reference/$sample/plan-1" "S5_POST_MODEL=$source/posted-model.json" \
                S5_LINK_CHOICE=1 S5_TRACE_CUT_COVERAGE=1 "${flags[@]}" \
                "$binary" plan "$source" "$dir/plan" --fronts wavefront >"$dir/plan.log" 2>&1
            shopt -s nullglob
            plans=("$dir/plan"/level-*-after.json)
            expected=10
            if [[ $sample == mold ]]; then expected=7; fi
            if [[ ${#plans[@]} != "$expected" ]]; then
                printf 'Expected %s offline levels for %s, found %s\n' "$expected" "$sample" "${#plans[@]}" >&2
                exit 1
            fi
            touch "$dir/plan/complete"
        fi
        if [[ ! -f "$dir/replay/complete" ]]; then
            for plan in "$dir/plan"/level-*-after.json; do
                name=${plan##*/}
                ln -sf "$(realpath "$plan")" "$dir/replay/$name"
                ln -sf "$source/${name%-after.json}.json" "$dir/scope/"
            done
            ln -sf "$source/summary.json" "$dir/scope/"
            printf '%s Replaying the offline %s arm for %s\n' "$(date -Is)" "$arm" "$sample"
            timeout --kill-after=15s 1200 env -i "PATH=$PATH" CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=4 \
                S5_SLIVER_GATES=1 S5_TRACE_LEVEL_GEOMETRY=1 "$binary" compare "$dir/scope" "$dir/replay" --residue-data \
                >"$dir/replay.log" 2>&1
            touch "$dir/replay/complete"
        fi
    done
done
