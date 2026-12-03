#!/usr/bin/env bash
# Enforce the per-strategy wall-clock plan budgets, one test at a time.
# Run after the check. See docs/integration.md.
#
# usage: scripts/timing.sh [--tier gate|slow|all]
#
# The gate tier holds the quick budget tests and runs with the gate; the slow
# tier holds the heavy sample budgets and runs on main after a batch lands,
# with scripts/check.sh --slow.
set -euo pipefail
cd "$(dirname "$0")/.."

tier=gate
case "${1:-}" in
    "") ;;
    --tier) tier="${2:?--tier needs gate, slow or all}" ;;
    --tier=*) tier="${1#--tier=}" ;;
    -h|--help) sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
esac

# Each entry is a nextest filterset over the workspace build, so no crate is
# rebuilt with different features. Entries ending in " ignored" select tests
# marked #[ignore] that run only here.
gate=(
    "package(chipwise-cam) & kind(lib) & test(engine::contour::tests)"
    "package(chipwise-cam) & kind(lib) & test(engine::next_floor::tests)"
    "package(chipwise-cam) & kind(lib) & test(engine::next_wall::tests)"
    "package(chipwise-cam) & kind(lib) & test(engine::tests::surface::scallop)"
    "package(chipwise-cam) & kind(lib) & test(engine::tests::rest)"
    "package(chipwise-cam) & kind(lib) & test(engine::holes::tests)"
    "binary_id(chipwise-contact::clearance_access_map) & test(plan_budget)"
    "binary_id(chipwise-gate::plan) & test(swarf)"
    "binary_id(chipwise-ops-prismatic::floor_acceptance)"
    "binary_id(chipwise-ops-prismatic::wall_acceptance)"
    "binary_id(chipwise-ops-prismatic::chamfer)"
    "binary_id(chipwise-ops-prismatic::holes)"
    "package(chipwise-ops-rotary) & kind(lib) & test(auto_index)"
)
slow=(
    "package(chipwise-cam) & kind(lib) & test(engine::tests::stock_timing::mold_rest_) ignored"
    "package(chipwise-cam) & kind(lib) & test(engine::roughing::tests::roughing_sample_manifold) ignored"
    "binary_id(chipwise-gate::plan) & test(barrel)"
    "binary_id(chipwise-cam-server::api) & test(manifold_verifies_with_top_roughing_enabled)"
)
case "$tier" in
    gate) selected=("${gate[@]}") ;;
    slow) selected=("${slow[@]}") ;;
    all) selected=("${gate[@]}" "${slow[@]}") ;;
    *) echo "unknown tier: $tier" >&2; exit 2 ;;
esac

# Join the entries into one filterset for normal tests and one for ignored ones.
normal="" ignored=""
for entry in "${selected[@]}"; do
    if [[ "$entry" == *" ignored" ]]; then
        ignored+="${ignored:+ | }(${entry% ignored})"
    else
        normal+="${normal:+ | }($entry)"
    fi
done

# Budgets are measured with the planner's full thread pool.
unset RAYON_NUM_THREADS
export CHIPWISE_ENFORCE_PLAN_BUDGET=1

run_budgets() {
    local status=0
    if [[ -n "$normal" ]]; then
        cargo nextest run --locked --cargo-profile ci --profile timing --workspace \
            --test-threads 1 -E "$normal" || status=1
    fi
    if [[ -n "$ignored" ]]; then
        cargo nextest run --locked --cargo-profile ci --profile timing --workspace \
            --test-threads 1 --run-ignored only -E "$ignored" || status=1
    fi
    return "$status"
}

# Load only slows a plan down, so a budget met on a busy host is met. Run at
# once; only when something fails, wait for the one-minute load average to
# drop below TIMING_MAX_LOAD (for at most TIMING_MAX_WAIT seconds) and run
# again, and let that run decide.
loadavg() {
    if [[ -r /proc/loadavg ]]; then
        cut -d' ' -f1 /proc/loadavg
    else
        sysctl -n vm.loadavg | tr -d '{}' | awk '{print $1}'
    fi
}
wait_for_quiet() {
    local load waited=0 max_load="${TIMING_MAX_LOAD:-12}" max_wait="${TIMING_MAX_WAIT:-1800}"
    while :; do
        load="$(loadavg)"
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

echo "timing: $tier budgets at load $(loadavg)"
started=$SECONDS
if run_budgets; then
    echo "timing: $tier budgets passed in $((SECONDS - started)) s"
    exit 0
fi
echo "timing: a budget failed at load $(loadavg); retrying on a quiet host"
wait_for_quiet
started=$SECONDS
run_budgets
echo "timing: $tier budgets passed on retry in $((SECONDS - started)) s"
