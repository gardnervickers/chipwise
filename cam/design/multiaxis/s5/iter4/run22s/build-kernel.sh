#!/usr/bin/env bash
# Run inside the project Nix shell from the Chipwise worktree root.
set -euo pipefail

output=${1:?Supply the adapter output path}
dependencies=${CARGO_TARGET_DIR:-target}/release/deps
arguments=()
for crate in chipwise_camcore chipwise_cutter chipwise_geom chipwise_toolpath chipwise_ops_prismatic serde serde_json; do
    libraries=("$dependencies/lib$crate-"*.rlib)
    if [[ ${#libraries[@]} != 1 || ! -f ${libraries[0]} ]]; then
        echo "Expected one release library for $crate in $dependencies" >&2
        exit 1
    fi
    arguments+=(--extern "$crate=${libraries[0]}")
done
rustc --edition 2024 -C opt-level=3 -L "dependency=$dependencies" "${arguments[@]}" \
    cam/design/multiaxis/s5/iter4/run22s/kernel_coupon.rs -o "$output"
