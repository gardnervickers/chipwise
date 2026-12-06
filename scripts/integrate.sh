#!/usr/bin/env bash
# Land ready side branches on main through one full check. See docs/integration.md.
#
# usage: scripts/integrate.sh [--push] [--no-check] BRANCH...
#
# Merges each origin BRANCH (--no-ff) onto the latest origin/main in this
# checkout, runs scripts/preflight.sh and then the full scripts/check.sh once, and on red bisects by
# dropping branches until the green subset is found. With --push, the green
# result fast-forwards origin/main. Run it from a dedicated integration worktree.
set -euo pipefail

# The checkout is reset below, which would rewrite this file under bash.
if [[ -z "${INTEGRATE_REEXEC:-}" ]]; then
    copy="$(mktemp -t integrate.XXXXXX.sh)"
    cp "$0" "$copy"
    INTEGRATE_REEXEC="$copy" INTEGRATE_ROOT="$(cd "$(dirname "$0")/.." && pwd)" \
        exec bash "$copy" "$@"
fi
trap 'rm -f "$INTEGRATE_REEXEC"' EXIT

ROOT="$INTEGRATE_ROOT"
LOGS="${INTEGRATE_LOGS:-$ROOT/../integration-logs}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-8}"
push=0
check=1
branches=()
for arg in "$@"; do
    case "$arg" in
        --push) push=1 ;;
        --no-check) check=0 ;;
        -h|--help) sed -n '2,9p' "$INTEGRATE_REEXEC" | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) echo "unknown option: $arg" >&2; exit 2 ;;
        *) branches+=("$arg") ;;
    esac
done
if ((${#branches[@]} == 0)); then
    echo "usage: scripts/integrate.sh [--push] [--no-check] BRANCH..." >&2
    exit 2
fi
if ((push && !check)); then
    echo "--push requires the full check" >&2
    exit 2
fi

cd "$ROOT"
mkdir -p "$LOGS"
exec 9>"$LOGS/.lock"
flock -n 9 || { echo "another integration run holds $LOGS/.lock" >&2; exit 1; }
if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
    echo "integration checkout $ROOT has tracked changes; refusing to reset it" >&2
    exit 1
fi
if [[ ! -d cam/vendor ]]; then
    echo "cam/vendor is missing; copy it from the main checkout first" >&2
    exit 1
fi

robo-git fetch --quiet origin main "${branches[@]}"
base="$(git rev-parse FETCH_HEAD)"
accepted="$base"
stamp="$(date +%Y%m%d-%H%M%S)"
run=0
landed=() conflicted=() failed=()

# Preflight first: stale goldens, ratchets and test-build errors go red in
# about two minutes instead of after the full check. Then the full check, then
# the wall-clock plan budgets, enforced one test at a time.
full_check() {
    scripts/preflight.sh && scripts/check.sh && scripts/timing.sh
}

# Merge the branches onto $accepted; set $merge_result to the ones that merged cleanly.
merge_onto_accepted() {
    git checkout --quiet --detach "$accepted"
    merge_result=()
    local branch
    for branch in "$@"; do
        if git merge-base --is-ancestor "origin/$branch" HEAD; then
            echo "already on main: $branch" >&2
        elif robo-git merge --quiet --no-ff --no-edit -m "Integrate $branch" "origin/$branch" >/dev/null 2>&1; then
            merge_result+=("$branch")
        else
            git merge --abort 2>/dev/null || true
            echo "conflict: $branch does not merge onto $(git rev-parse --short HEAD)" >&2
            conflicted+=("$branch")
        fi
    done
}

# Try a set on top of $accepted; accept it on green, otherwise split it.
try_set() {
    merge_onto_accepted "$@"
    local -a merged=("${merge_result[@]}")
    ((${#merged[@]})) || return 0
    if ((!check)); then
        accepted="$(git rev-parse HEAD)"; landed+=("${merged[@]}"); return 0
    fi
    run=$((run + 1))
    local log="$LOGS/$stamp-$run.log"
    echo "check $run: ${merged[*]} (log $log)"
    local started=$SECONDS
    if nix develop "git+file://$ROOT" -c bash -c "$(declare -f full_check); full_check" >"$log" 2>&1; then
        echo "  green in $(( (SECONDS - started) / 60 )) min"
        accepted="$(git rev-parse HEAD)"; landed+=("${merged[@]}"); return 0
    fi
    echo "  red in $(( (SECONDS - started) / 60 )) min"
    if ((${#merged[@]} == 1)); then
        failed+=("${merged[0]} $log"); tail -n 30 "$log" | sed 's/^/    /'; return 0
    fi
    local half=$(( ${#merged[@]} / 2 ))
    try_set "${merged[@]:0:half}"
    try_set "${merged[@]:half}"
}

try_set "${branches[@]}"
git checkout --quiet --detach "$accepted"

echo
echo "base:       $(git rev-parse --short "$base")"
echo "result:     $(git rev-parse --short "$accepted")"
echo "landed:     ${landed[*]:-none}"
echo "conflicted: ${conflicted[*]:-none}"
for entry in "${failed[@]}"; do echo "red:        $entry"; done
if ((push)) && [[ "$accepted" != "$base" ]]; then
    robo-git push origin "$accepted:refs/heads/main"
    echo "pushed main -> $(git rev-parse --short "$accepted")"
fi
((${#conflicted[@]} + ${#failed[@]} == 0))
