#!/bin/sh
# Seconds-long handoff check: every allowance ratchet, Rust and Node.
# Run inside `nix develop`. See scripts/ratchets.py and docs/integration.md.
set -eu
exec python3 "$(dirname "$0")/ratchets.py" "$@"
