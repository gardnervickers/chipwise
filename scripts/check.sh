#!/bin/sh
# Run once on a frozen review candidate. Workers use focused checks.
set -eu
exec python3 "$(dirname "$0")/check.py" "$@"
