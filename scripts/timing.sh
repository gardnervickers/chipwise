#!/usr/bin/env bash
# Enforce the per-strategy wall-clock plan budgets, one test at a time.
# Run after the full check on a quiet host. See docs/integration.md.
#
# usage: scripts/timing.sh
set -euo pipefail
cd "$(dirname "$0")/.."

# Each entry is one cargo test selection. A trailing --ignored also runs the
# ignored budget gates it selects. The heavy posted-replay sample suites stay
# out of this step; their budgets are checked when their owners run them.
steps=(
    "-p chipwise-cam --lib engine::contour::tests"
    "-p chipwise-cam --lib engine::next_floor::tests"
    "-p chipwise-cam --lib engine::next_wall::tests"
    "-p chipwise-cam --lib engine::tests::surface::scallop"
    "-p chipwise-cam --lib engine::tests::rest"
    "-p chipwise-cam --lib engine::holes::tests"
    "-p chipwise-cam --lib engine::tests::stock_timing::mold_rest_ --ignored"
    "-p chipwise-cam --test bracket_plan_budget --ignored"
    "-p chipwise-cam --lib engine::roughing::tests::roughing_sample_manifold --ignored"
    "-p chipwise-contact --test clearance_access_map plan_budget"
    "-p chipwise-gate --test plan swarf"
    "-p chipwise-gate --test plan barrel"
    "-p chipwise-ops-prismatic --test floor_acceptance"
    "-p chipwise-ops-prismatic --test wall_acceptance"
    "-p chipwise-ops-prismatic --test chamfer"
    "-p chipwise-ops-prismatic --test holes"
    "-p chipwise-ops-rotary --lib auto_index"
    "-p chipwise-cam-server --test api manifold_verifies_with_top_roughing_enabled"
)

# Wall-clock budgets only mean something on a quiet host. Wait for the
# one-minute load average to drop below TIMING_MAX_LOAD before each step,
# for at most TIMING_MAX_WAIT seconds in total, and log the load used.
max_load="${TIMING_MAX_LOAD:-12}"
max_wait="${TIMING_MAX_WAIT:-1800}"
waited=0
wait_for_quiet() {
    local load
    while :; do
        read -r load _ </proc/loadavg
        if awk -v l="$load" -v m="$max_load" 'BEGIN { exit !(l < m) }'; then
            echo "timing: load $load"
            return
        fi
        if ((waited >= max_wait)); then
            echo "timing: load $load is still at or above $max_load after ${waited} s; running anyway"
            return
        fi
        sleep 15
        waited=$((waited + 15))
    done
}

export CHIPWISE_ENFORCE_PLAN_BUDGET=1
for step in "${steps[@]}"; do
    wait_for_quiet
    read -ra args <<<"$step"
    filters=() extra=()
    for arg in "${args[@]}"; do
        if [[ "$arg" == --ignored ]]; then extra+=(--ignored); else filters+=("$arg"); fi
    done
    echo "timing: $step"
    started=$SECONDS
    cargo test --locked --profile ci "${filters[@]}" -- --test-threads=1 "${extra[@]}"
    echo "timing: $step passed in $((SECONDS - started)) s"
done
