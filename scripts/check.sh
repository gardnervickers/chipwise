#!/bin/sh
# Run once on a frozen review candidate. Use --fast during development.
set -eu
exec python3 "$(dirname "$0")/check.py" "$@"
