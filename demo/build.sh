#!/bin/sh
# Build the preserved upstream reference with the pinned Chipwise build tools.
set -eu
exec "$(dirname "$0")/../scripts/build-web.sh" --reference "$@"
