#!/usr/bin/env bash
# Enforce the per-strategy wall-clock plan budgets, one test at a time.
# Run after the check. See docs/integration.md.
#
# usage: scripts/timing.sh [--tier gate|slow|all]
#        scripts/timing.sh --save-base
#
# The gate tier holds the quick budget tests and runs with the gate; the slow
# tier holds the heavy sample budgets and runs on main after a batch lands,
# with scripts/check.sh --slow. --save-base keeps main's budget test binaries
# for paired comparisons (scripts/paired_timing.py); run it on main after a
# batch lands green.
set -euo pipefail
cd "$(dirname "$0")/.."

tier=gate
save_base=0
case "${1:-}" in
    "") ;;
    --save-base) save_base=1; tier=all ;;
    --tier) tier="${2:?--tier needs gate, slow or all}" ;;
    --tier=*) tier="${1#--tier=}" ;;
    -h|--help) sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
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
    "binary_id(chipwise-cam::bracket_plan_budget) ignored"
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

if ((save_base)); then
    expression="$normal${ignored:+ | $ignored}"
    exec python3 scripts/paired_timing.py save-base "$expression"
fi

target_dir="$(cargo metadata --locked --no-deps --format-version 1 |
    python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"
junit="$target_dir/nextest/timing/junit.xml"
failed="$(mktemp -t timing-failed.XXXXXX)"
trap 'rm -f "$failed"' EXIT

# Run the selected budget tests and list the failures in $failed.
run_budgets() {
    local status=0
    : >"$failed"
    if [[ -n "$normal" ]]; then
        cargo nextest run --locked --cargo-profile ci --profile timing --workspace \
            --test-threads 1 -E "$normal" || status=1
        ((status == 0)) || python3 scripts/paired_timing.py failures "$junit" "$failed"
    fi
    if [[ -n "$ignored" ]]; then
        if ! cargo nextest run --locked --cargo-profile ci --profile timing --workspace \
            --test-threads 1 --run-ignored only -E "$ignored"; then
            status=1
            python3 scripts/paired_timing.py failures "$junit" "$failed"
        fi
    fi
    return "$status"
}

# Load only slows a plan down, so a budget met on a busy host is met. Run at
# once. When a budget fails on a busy host, run the failed tests paired with
# main's saved binaries under the same load (scripts/paired_timing.py): the
# candidate passes when it is no slower than main. On a quiet host, or with
# no saved base, wait for the one-minute load average to drop below
# TIMING_MAX_LOAD (for at most TIMING_MAX_WAIT seconds) and let one more
# absolute run decide.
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
load="$(loadavg)"
echo "timing: a budget failed at load $load"
if awk -v l="$load" -v m="${TIMING_MAX_LOAD:-12}" 'BEGIN { exit !(l >= m) }'; then
    set +e
    python3 scripts/paired_timing.py compare "$failed"
    paired=$?
    set -e
    if ((paired == 0)); then
        echo "timing: $tier budgets match main under load; passed in $((SECONDS - started)) s"
        exit 0
    fi
    if ((paired == 1)); then
        echo "timing: $tier budgets failed against main" >&2
        exit 1
    fi
fi
echo "timing: retrying on a quiet host"
wait_for_quiet
started=$SECONDS
run_budgets
echo "timing: $tier budgets passed on retry in $((SECONDS - started)) s"
