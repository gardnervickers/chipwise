#!/usr/bin/env bash
# Run this after generating crates/chipwise/tests/plate_width.rs.
set -euo pipefail

: "${CW_PLATE_STEP:?Set CW_PLATE_STEP to the generated plate.step}"
: "${CW_WIDTH_OUTPUT:?Set CW_WIDTH_OUTPUT to the output directory}"
export CW_ROUGHING_CASES=plate
export CW_ROUGHING_ENGAGEMENT_MM="${CW_ROUGHING_ENGAGEMENT_MM:-1}"
export CW_WIDTH_WITNESSES='{"boss":[29,29,12],"deck":[74,53,17.5],"skin":[74,53,18.5],"boss_throat":[20,29,7],"bowl_center":[44,29,7],"shelf":[13,29,14],"keyway":[66,29,12],"edge":[84,29,10],"mount":[6,6,9]}'
export RAYON_NUM_THREADS="${RAYON_NUM_THREADS:-2}"
mkdir -p "$CW_WIDTH_OUTPUT"

run() (
    label=$1
    shift
    unset CW_WIDTH_PCT CW_WIDTH_MM CW_WIDTH_FEED CW_WIDTH_RPM CW_WIDTH_STEPDOWN_MM
    unset CW_ROUGHING_DEPTH_FIRST CW_ROUGHING_TRAVERSAL
    env "$@" cargo test --profile quick -p chipwise --test plate_width -- --ignored --nocapture \
        > "$CW_WIDTH_OUTPUT/$label.log" 2>&1
    sed -n '/^AUDIT /s/^AUDIT /'"$label"' AUDIT /p' "$CW_WIDTH_OUTPUT/$label.log"
)

case "${1:-matrix}" in
    matrix)
        run calculated CW_ROUGHING_TRAVERSAL=levelFirst
        run cap10-step06 CW_WIDTH_PCT=10 CW_WIDTH_MM=0.6 CW_ROUGHING_TRAVERSAL=levelFirst
        run cap15-step06 CW_WIDTH_PCT=15 CW_WIDTH_MM=0.6 CW_ROUGHING_TRAVERSAL=levelFirst
        run cap15-step09 CW_WIDTH_PCT=15 CW_WIDTH_MM=0.9 CW_ROUGHING_TRAVERSAL=levelFirst
        run cap10-step09 CW_WIDTH_PCT=10 CW_WIDTH_MM=0.9 CW_ROUGHING_TRAVERSAL=levelFirst
        run cap15-step09-depth CW_WIDTH_PCT=15 CW_WIDTH_MM=0.9 CW_ROUGHING_TRAVERSAL=depthFirst CHIPWISE_CAM_TIMINGS=1
        ;;
    held-cut-settings)
        common=(CW_WIDTH_STEPDOWN_MM=3 CW_WIDTH_FEED=3000 CW_WIDTH_RPM=21000
                CW_ROUGHING_TRAVERSAL=levelFirst CW_ROUGHING_ENGAGEMENT_MM=2)
        run held-cap10-step06 "${common[@]}" CW_WIDTH_PCT=10 CW_WIDTH_MM=0.6
        run held-cap15-step06 "${common[@]}" CW_WIDTH_PCT=15 CW_WIDTH_MM=0.6
        ;;
    *)
        echo "Unknown comparison ${1}" >&2
        exit 2
        ;;
esac
