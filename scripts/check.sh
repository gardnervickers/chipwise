#!/bin/sh
# Run once on the frozen review candidate. Workers use package-specific checks.
set -eu
exec python3 "$(dirname "$0")/check.py" "$@"
