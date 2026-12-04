# S5 run 57v on NixOS

The Mac patch applied cleanly to `c9c45ce1`. The independent runtime gate is blocked. The available NixOS build trees had no matching prepared-native executable, and the Mac receipts and capture helper were unavailable. The run used the prebuilt-only reading of “Build nothing new.” FAIL marks an unmet verification requirement. Runtime behavior remains unmeasured.

| Claim | Verdict | NixOS result | Mac reference |
|---|---|---|---|
| 1. Bracket prepared audit, decoded coverage, and posted replay | FAIL (blocked) | No native invocation or exit code. 0 of 7 level receipts and 0 of 3 final artifacts (coverage, replay, NC) available. | 38,644 audited and decoded, all clear. Native exit 0, 0 contacts, 0 unresolved, 0 omitted cuts or entries, and 0 validation errors, gouges, collisions, or stock-crossing rapids. |
| 2. Pinned production camcheck and six zero gates | FAIL (blocked) | Pinned executable listed the expected ignored test, exit 0. It had no native schedule to replay. 0 of 6 gates measured. | Test exit 0. Omitted cuts 0, omitted entries 0, engaged fed links 0 moves and 0 mm, wrong-direction cutting 0 mm, rapid collisions 0, entry violations 0. |
| 3. Strict native decoded floor travel | FAIL (blocked) | No native NC or prepared stream. 0 chords available to map or measure. | 640 horizontal fed floor chords, 0 stock witnesses, maximum centre excursion 0.000045244 mm and maximum protected-radius deficit 0.000021607 mm, both under 0.0001 mm. |
| 4. Native decoded non-cutting time | FAIL (blocked) | No decoded cycle split. | 179.744 s total, comprising 118.114 s fed links and 61.630 s rapids. |
| 5. Default adaptive and pocket bytes versus `c9c45ce1` | FAIL (blocked) | 0 of 18 pairs captured. The ignored `run53_default_bytes` helper is absent from both local app revisions and the available test binaries. | 18 of 18 against `c93d07d2`. |

Mac per-level audited and clear counts are L0 9,643, L1 9,470, L2 8,920, L3 3,032, L4 3,018, L5 3,198, and L6 1,363. NixOS per-level counts are unavailable.

## Verified inputs and setup

| Item | ID or SHA-256 |
|---|---|
| App base commit | `c9c45ce18e92888a031c12eeb5f4e14001f33c6f` |
| App base tree | `b44a56b30fff5d46bda53f3baab6d334983a105a` |
| Patched app commit | `ff3263a6dfc11bd2e01ec3afb2285a9d5248fe0f` |
| Patched app tree | `a1c9bb34cd4a0c86b057df9985d0994ebd1952f5` |
| Spike commit | `a54a5d7c4c81ce2b0de54e9bd4b358dd8730967f` |
| Spike tree | `05f4bda394e1067c5077c31a4c02ea32dbda70e9` |
| Patch envelope commit | `dd898251b47f950355ec1e0e8048e6ef4b73ca55` |
| Stable patch ID, envelope and applied commit | `11ebf5f21941b297794829dbf37c00c62bb808bf` |
| Patch SHA-256 | `c61d5283c214aa71ea63b155761053e2be49264016a18c7ffce27b2aa3f02e12` |
| Bracket STEP SHA-256 | `118a654a7f4e7d6e785a3ad91130f636d32a9db59b8e359142c476f12139bbaf` |
| Manifold STEP SHA-256 | `00076182e0a5488ab1c2200235d182e58a6e028860585df1d63a591cf0ad5028` |
| Mold STEP SHA-256 | `55aab00396bdb3ae5b85a54895688425cc493879638a29affc00f8324535b96c` |
| Cached NixOS camcheck SHA-256 | `cb34867ee12bf40e8197800724b5e612f5d2e4d255aeed5a3cd80c89383fed60` |
| Restored spike Cargo.toml SHA-256 | `8aeb282fbd2926e0ab9b0758173c2903364e097e45d31569f6778684fac1bcc2` |
| Restored spike Cargo.lock SHA-256 | `8767fcedf3c936efecd2055678a3397daa049bcf24ba6576883e2b8af3d24757` |
| Scratch override lock SHA-256 | `577db132ba52858cfcae7df9a5873f4a7c27c4924eba4bfb389e895afcc387e6` |

The three STEP inputs matched between the app and spike. The cached camcheck comes from the earlier NixOS `4605c8c2` pin with receipt-only NC and decoded trace capture. It resolves to `/tmp/s5-run46v/production/release/deps/chipwise_cam-00808fe9f119f2fc`. The Mac executable hash was referenced through a Mac-local file.

## Commands executed

The development shell reported Rust and Cargo 1.98.1. Cargo metadata and the cached harness listing ran serially with `nice -n 15`, `CARGO_BUILD_JOBS=4`, `RUST_TEST_THREADS=4`, and `RAYON_NUM_THREADS=1`.

```sh
# App worktree
git show a54a5d7c:cam/design/multiaxis/s5/iter4/run57-mac/native-link.patch \
  > /tmp/s5-run57v/native-link.patch
git apply --check /tmp/s5-run57v/native-link.patch
robo-git am /tmp/s5-run57v/native-link.patch
git rev-parse HEAD HEAD^ 'HEAD^{tree}'
git patch-id --stable < /tmp/s5-run57v/native-link.patch
git show HEAD | git patch-id --stable

# Spike worktree
nix develop ~/src/github.com/gardnervickers/chipwise -c nice -n 15 \
  env CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 RAYON_NUM_THREADS=1 \
  bash /tmp/s5-run57v/native-metadata-app-lock.sh
nix develop ~/src/github.com/gardnervickers/chipwise -c nice -n 15 \
  env CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 RAYON_NUM_THREADS=1 \
  /tmp/s5-run49v/receipts/production/release/deps/chipwise_cam \
  s5_after_camcheck --ignored --list
```

The metadata script pointed all nine optional Chipwise dependencies at the patched app worktree. The first locked resolution needed a lock update to add `chipwise-trig`. Allowing an offline update from the spike lock then failed on uncached `ahash 0.8.15`. Seeding with the app lock resolved the Linux graph offline and passed a second `--locked` metadata invocation. This scratch resolution used the app's package pins where available. The metadata graph confirmed `prepared-native` and `native-adapter`, with all nine direct Chipwise crates from the app worktree. The script restored the original spike manifest and lock, and `cmp` and `git diff --exit-code` confirmed both. No capture helper was changed.

## Reconstructed runtime commands

The spike CLI takes the STEP fixture and an output directory. The native adapter writes `prepared-stream.json`, `prepared-audit.json`, the seven `level-*-after.json` schedules and, after successful native replay, `native-coverage.json`, `native-replay.json` and `native.nc`. The camcheck uses the same directory for the after-path schedules. The following commands were reconstructed but did not run.

```sh
app="$HOME/src/github.com/gardnervickers/chipwise-wt/s5-native-app"
run=/tmp/s5-run57v
pin=/tmp/s5-run49v/receipts/production/release/deps/chipwise_cam

nix develop ~/src/github.com/gardnervickers/chipwise -c nice -n 15 \
  env CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 RAYON_NUM_THREADS=1 \
  "$run/target/release/s5" plan-native "$app/cam/samples/bracket.step" "$run/live"

nix develop ~/src/github.com/gardnervickers/chipwise -c nice -n 15 \
  env CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 RAYON_NUM_THREADS=1 \
  S5_SAMPLE=bracket S5_AFTER_DIR="$run/live" \
  S5_AFTER_CAMCHECK="$run/pinned-camcheck.json" \
  S5_VERIFY_NC="$run/pinned.nc" S5_VERIFY_DECODED_TRACE="$run/pinned.tsv" \
  "$pin" s5_after_camcheck --ignored --nocapture --test-threads=4
```

The candidate executable would come from `cargo build --release --offline --locked -j 4 --features prepared-native` in the spike with the temporary override and `CARGO_TARGET_DIR=/tmp/s5-run57v/target`. The strict comparison needs the actual native XYZ words and rapid/feed modes, the prepared source identities in order, and chronological stock removal with zero credit for the first absolute NC command. For byte parity, the Mac names `cargo test --offline --locked --release -j 4 -p chipwise-cam --lib engine::roughing::tests::run53_default_bytes -- --ignored --exact --nocapture`. The capture requires one run per app revision and exact comparison of the resulting 18 artifact pairs.

The secondary focused tests were also blocked by the lack of matching patched test executables. No Cargo compilation, full check, or push ran.
