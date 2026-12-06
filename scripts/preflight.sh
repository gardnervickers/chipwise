#!/bin/sh
# Two-minute handoff check: goldens, ratchets, test build, Node tests.
# Run inside `nix develop`. See scripts/preflight.py and docs/integration.md.
set -eu
exec python3 "$(dirname "$0")/preflight.py" "$@"
