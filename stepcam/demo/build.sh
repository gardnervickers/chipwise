#!/bin/sh
# Static page + native CAM + the separately qualified native STEP extractor.
# Requires the project's Rust/WASM tools and SPECIFY_ARTIFACT pointing at the
# retained build-specify.py artifact. Unknown/old extractors refuse packaging.
set -eu
cd "$(dirname "$0")/.."
python3 scripts/fetch_camlib.py
: "${SPECIFY_ARTIFACT:?Set SPECIFY_ARTIFACT to the qualified native STEP artifact directory}"
output=${CHIPWISE_SITE_DIR:-site}
case "$output" in /*) ;; *) output="$PWD/$output" ;; esac
if [ -e "$output" ]; then
  echo "Refusing to overwrite existing site: $output" >&2
  exit 1
fi
mkdir -p "$output/licenses"
python3 scripts/package-specify.py "$SPECIFY_ARTIFACT" "$output/specify"
wasm-pack build rust --release --target web --no-typescript --no-pack --no-opt --out-dir "$output/step2cam" -- --locked
cp demo/index.html demo/app.js demo/sim.js demo/worker.js demo/worker-runtime.js demo/profile-store.js demo/step-unit-policy.js demo/style.css demo/tool-library-manager.js demo/tool-library-manager.css demo/machine-profile-manager.js demo/machine-profile-manager.css "$output/"
cp samples/two-sided-block.step samples/plate.step "$output/"
cp demo/tools.json "$output/tools.json"
python3 - "$output/materials.json" <<'PY'
import json,sys
from pathlib import Path
Path(sys.argv[1]).write_text(json.dumps(sorted(p.stem for p in Path('../mymill_feeds/profiles/materials').glob('*.yaml')))+'\n')
PY
rm -f "$output/step2cam/.gitignore"
cp LICENSE "$output/licenses/step2cam-LICENSE.txt"
cp vendor/camlib/LICENSE "$output/licenses/camlib-LICENSE.txt"
cp ../licenses/specify-core-Apache-2.0.txt "$output/licenses/specify-core-LICENSE.txt"
python3 scripts/site-manifest.py "$output"
