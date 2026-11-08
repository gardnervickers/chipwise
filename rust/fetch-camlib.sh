#!/bin/sh
# Materialize the pinned, verified public source without changing Git state.
set -eu
exec python3 "$(dirname "$0")/../scripts/fetch_camlib.py" "$@"
