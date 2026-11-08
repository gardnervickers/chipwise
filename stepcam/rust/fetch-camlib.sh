#!/bin/sh
set -eu
exec python3 "$(dirname "$0")/../scripts/fetch_camlib.py" "$@"
