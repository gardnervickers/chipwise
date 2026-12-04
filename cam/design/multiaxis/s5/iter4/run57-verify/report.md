# S5 run 57v on NixOS

| Claim | Verdict | NixOS result |
|---|---|---|
| 1. Bracket native audit, decoded coverage and posted replay | PASS | Native exit 0. All 38,644 moves clear, with 0 contacts and 0 unresolved. The post decoded all 38,644 supplied moves, with 0 omitted cuts and 0 omitted entries. Replay measured 0 validation errors, 0 mm gouge, 0 collisions and 0 rapids through stock. |
| 2. Pinned production camcheck | PASS | Exit 0. Omitted cut chords 0, omitted entry chords 0, engaged fed links 0 moves and 0 mm, wrong-direction cutting 0 moves and 0 mm, rapid stock collisions 0, entry violations 0. |
| 3. Strict decoded floor-travel geometry | PASS | Mapped all 38,644 native motion commands to their prepared sources. Checked 640 horizontal fed floor chords, with 0 stock witnesses. The largest centre excursion was 0.000045244 mm to the shown precision and the largest protected-radius deficit was 0.000021607 mm. Zero chords reached 0.0001 mm. |
| 4. Native decoded non-cutting time | PASS | 179.744 s, from 118.114 s fed links and 61.630 s rapids. |
| 5. Adaptive and pocket byte parity against `c9c45ce1` | PASS | 18 of 18 byte-identical pairs across Bracket, Manifold and Mold. |

## Bracket audit and replay

| Level | Audited | Clear | Contacts | Unresolved | Columns tested |
|---|---:|---:|---:|---:|---:|
| L0 | 9,643 | 9,643 | 0 | 0 | 759,528 |
| L1 | 9,470 | 9,470 | 0 | 0 | 2,059,560 |
| L2 | 8,920 | 8,920 | 0 | 0 | 2,226,379 |
| L3 | 3,032 | 3,032 | 0 | 0 | 2,174,287 |
| L4 | 3,018 | 3,018 | 0 | 0 | 2,703,736 |
| L5 | 3,198 | 3,198 | 0 | 0 | 2,901,857 |
| L6 | 1,363 | 1,363 | 0 | 0 | 32,495 |
| **Total** | **38,644** | **38,644** | **0** | **0** | **12,857,842** |

The counts match the Mac report at every level. The reference is `run57-mac/native.md` at spike commit `a54a5d7c`. Native replay measured a largest tip rounding error of 0.0000707104 mm and zero axis deviation. Its decoded total was 179.743674 s of non-cutting motion, with 118.113779 s fed and 61.629895 s rapid. The NixOS audit took 2,213.979 s wall time.

The frozen Linux camcheck completed one ignored test on the seven native after-path schedules. Each level had zero omitted cuts, zero omitted entries and zero rapid stock collisions. Its own replay estimated 147.157 s of non-cutting motion against its 622.367 s kernel baseline. The pin and native programs each contain 38,644 motion blocks, with differences in clearance motion and feed modes. Their first difference is NC line 9,650, where native uses a fed withdrawal to Z6 and the pin uses rapid, followed by a reconstructed transfer at Z10.1. Comparing XYZ and rapid/feed mode by raw block index yields 29,002 differences, including the index shift after that transfer. Comparing the unordered blocks leaves 54 unmatched blocks on each side. The Mac's auxiliary raw-program equivalence did not reproduce with this Linux pin.

## Native decimal and floor-stock checks

The scratch verifier read the actual XYZ and F words from `native.nc` as rational decimals. It mapped commands in order to unique prepared level, pass and chord IDs. It checked rapid/feed mode, endpoint error, positive motion along the prepared chord, and feed rounding. NC line 8, the initial absolute position, maps to the first prepared rapid endpoint and receives no stock-removal credit. The mapping recorded 37,562 cut commands, 931 fed travel commands and 151 rapid commands including the initial position.

The verifier selected actual horizontal fed travel at the posted floor. Counts from L0 through L6 were 113, 134, 99, 99, 105, 90 and 0. Rational predicates split each chord at section-boundary crossings and checked protected segment distances. It found 26 positive centre excursions and one positive protected deficit. The lower and upper bounds for the largest centre excursion both round to 0.000045243910 mm. The upper bound follows from the convexity of distance to each boundary edge on an outside interval. The clearance measurements use the exported section polylines.

The section stock verifier replayed the decoded trace on the 0.09375 mm cell-centre raster, using the native section's stock, removable region and protected exclusion. It clipped earlier removal chords to the tested plane with the 0.0001 mm posting step and checked each selected travel chord against the remaining mask before processing subsequent motion. It examined all 640 selected chords and reported zero contacts. The native replay and pinned camcheck provide the separate volumetric checks.

## Byte capture

The scratch ignored test `engine::roughing::tests::run53_default_bytes` reuses the app's `sample_job` and `post_sample` acceptance helpers, including the existing Mold stock and fixture setup. It enables only the sample roughing operation. Adaptive uses the default strategy, and pocket uses the same job with the `strategy = "pocket"` override. The test asserts the resolved strategy, requires a canonical path and a posted program with decoded moves, and writes serialized `Planned` JSON, canonical `Toolpath` JSON and the production post text. The exact same appended scratch test ran in both source trees and the script restored the original test files with `cmp`.

Capture exit codes were 0 on the patched tree and 0 on the base tree. The byte comparison exited 0.

| Artifact | Bytes per artifact | SHA-256 |
|---|---:|---|
| `bracket/adaptive/plan.json` | 4715638 | `436263f572d7a355a8d579161c3dc8c551da6e4772d8a1a8276c0fb79f862471` |
| `bracket/adaptive/toolpath.json` | 4153219 | `0c132a083aaba3d3c4c331ec3b9708f97de85a6f78c4fc8c35f7badae925e24f` |
| `bracket/adaptive/posted.nc` | 918367 | `aba44dd5222be566dfeb3d1bde32a362ddf9c279709e459fb72b59425aabbbe9` |
| `bracket/pocket/plan.json` | 3526283 | `3688d6978c27193529a49301cd72e2520ec32d734edabfdaded88634a3a27917` |
| `bracket/pocket/toolpath.json` | 2963839 | `ed6738ad17c3bee8bc1cc1f009b954244a97b81e82698a79e6a9bc1caf64aebe` |
| `bracket/pocket/posted.nc` | 639626 | `dbf1f39aeff0f187789404ef4d55a6cdc170b6ea8f054b30b8604fc08505b896` |
| `manifold/adaptive/plan.json` | 9817138 | `b0ca1f33733703386caea334918dc12430d6405d6cbf388b45e7daaa4d40e499` |
| `manifold/adaptive/toolpath.json` | 9219411 | `a0de6483284a5c319068f4691f26de6308cca2f35796eb813c5a33b474fda2bb` |
| `manifold/adaptive/posted.nc` | 1952613 | `dafe8320b094bfdd0ed9aff844840c198d038e2a7aa39445e63e87fed27e94cf` |
| `manifold/pocket/plan.json` | 7937182 | `f95685258cc2aa9de3a22bdcf7da177aa8cc00d8fbd7dfc7b2ce945eb44d2a45` |
| `manifold/pocket/toolpath.json` | 7339430 | `456ed0d5f24c02fb418d5fe21b18d1234d69c373a20ee8e777c668d9206dc34b` |
| `manifold/pocket/posted.nc` | 1525896 | `91d24aae9e9024f16370b0d9e10ade043106e27f5525b593cdb9241094546d7c` |
| `mold/adaptive/plan.json` | 7530324 | `56bc9d8f2320ca548d65adec131378a38e0e8939de56cfc4eb6a0f9c1e1dcdaf` |
| `mold/adaptive/toolpath.json` | 5226102 | `9759c6071b69e9773bd89cc6626df179e4f364b32e76fcd7d7195081ca866ec5` |
| `mold/adaptive/posted.nc` | 1148711 | `599cd3b5f3d8a05c108ad7ad9449945c00a88914547342415ad9d12dad86f0d9` |
| `mold/pocket/plan.json` | 5971925 | `4843d8330dcdf1a21e94913540723de42db16cac86422306786575c61b737f6b` |
| `mold/pocket/toolpath.json` | 3667678 | `2d6d81478f3fe69e418c431938de8082c88b8fda088a486ed63af21f21df052d` |
| `mold/pocket/posted.nc` | 796028 | `9c1a9a1a5ada7434a3afb2d84d320b852d41582be65ccd5676a5a0c627e99b95` |

## Focused tests

| Command arguments after `cargo test --offline --locked --release -j 4` | Passed | Failed | Ignored | Exit |
|---|---:|---:|---:|---:|
| `-p chipwise-camcore --lib link::` | 33 | 0 | 0 | 0 |
| `-p chipwise-camcore --test link_entries --test link_clearance --test link_audit --test pipeline_review_link` | 46 | 0 | 1 | 0 |
| `-p chipwise-camcore --test link_audit prepared_` | 7 | 0 | 0 | 0 |
| `-p chipwise-cam --lib engine::roughing::` | 13 | 0 | 8 | 0 |
| `-p chipwise-gcode --test fixtures` | 2 | 0 | 0 | 0 |
| `-p chipwise-cam --test operation_catalog --test operation_kind_literals` | 3 | 0 | 0 | 0 |

`python scripts/generate-rust-feeds-fixtures.py --check` matched 311 cases and exited 0.

## Inputs and reproducibility

| Input | Commit, tree or SHA-256 |
|---|---|
| App base commit | `c9c45ce18e92888a031c12eeb5f4e14001f33c6f` |
| App base tree | `b44a56b30fff5d46bda53f3baab6d334983a105a` |
| Patched app commit | `ff3263a6dfc11bd2e01ec3afb2285a9d5248fe0f` |
| Patched app tree | `a1c9bb34cd4a0c86b057df9985d0994ebd1952f5` |
| Spike commit | `a54a5d7c4c81ce2b0de54e9bd4b358dd8730967f` |
| Spike tree | `05f4bda394e1067c5077c31a4c02ea32dbda70e9` |
| Patch envelope commit | `dd898251b47f950355ec1e0e8048e6ef4b73ca55` |
| Stable patch ID, envelope and applied commit | `11ebf5f21941b297794829dbf37c00c62bb808bf` |
| Patch file SHA-256 | `c61d5283c214aa71ea63b155761053e2be49264016a18c7ffce27b2aa3f02e12` |
| Bracket STEP SHA-256 | `118a654a7f4e7d6e785a3ad91130f636d32a9db59b8e359142c476f12139bbaf` |
| Manifold STEP SHA-256 | `00076182e0a5488ab1c2200235d182e58a6e028860585df1d63a591cf0ad5028` |
| Mold STEP SHA-256 | `55aab00396bdb3ae5b85a54895688425cc493879638a29affc00f8324535b96c` |
| App Cargo.lock SHA-256 | `5c03b02458079b2504b5c6ee7a9606d458d1ac05a672b8985dd9a3b43530c303` |
| App-seeded spike override Cargo.lock SHA-256 | `577db132ba52858cfcae7df9a5873f4a7c27c4924eba4bfb389e895afcc387e6` |
| Restored spike Cargo.toml SHA-256 | `8aeb282fbd2926e0ab9b0758173c2903364e097e45d31569f6778684fac1bcc2` |
| Restored spike Cargo.lock SHA-256 | `8767fcedf3c936efecd2055678a3397daa049bcf24ba6576883e2b8af3d24757` |
| Prepared-native NixOS executable SHA-256 | `f06fbbdcd8b3a2d5b277771323cde6bd5c6fd4948f8e4c644ef5596e2abe1545` |
| Pinned production camcheck executable SHA-256 | `cb34867ee12bf40e8197800724b5e612f5d2e4d255aeed5a3cd80c89383fed60` |
| Section stock verifier executable SHA-256 | `1df44312c653385eda3c0b4d54aa6937d5191d1ad6bfbfbead34db943975817b` |

The app patch was already applied by the first 57v pass. That pass extracted the patch envelope with `git show a54a5d7c:cam/design/multiaxis/s5/iter4/run57-mac/native-link.patch` and applied it with `robo-git am`. The app base was materialized for the byte check with `git archive c9c45ce1` in `/tmp/s5-run57v/base-src`, using the same `cam/vendor` symlink as the app worktree. The three STEP files have the same hashes in the app, base and spike.

The spike release build temporarily replaced the manifest paths for all nine optional Chipwise dependencies with absolute paths to the patched app's `crates/`. The script copied the app lock over the spike lock, resolved the offline Linux graph with `cargo metadata --offline --filter-platform x86_64-unknown-linux-gnu --format-version 1 --features prepared-native`, and checked the resulting lock against the first pass's app-seeded lock. The exit trap restored both Cargo files and `cmp` and `git diff --exit-code` verified their bytes.

The Linux camcheck is the frozen `4605c8c2` build from run 46v with receipt-only NC and decoded trace output. The reused run 49v section verifier consumes the new native trace and the native level section dumps.

## Commands

The jobs ran serially in the project shell, with Rust and Cargo 1.98.1, the requested `nice -n 15` invocation, four Cargo build jobs, four test threads and one Rayon thread. The observed native process had effective niceness 19 after inheriting the runner priority.

```sh
main="$HOME/src/github.com/gardnervickers/chipwise"
app="$HOME/src/github.com/gardnervickers/chipwise-wt/s5-native-app"
run=/tmp/s5-run57v
pin=/tmp/s5-run49v/receipts/production/release/deps/chipwise_cam
nixrun() {
  nix develop "$main" -c nice -n 15 env \
    CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 RAYON_NUM_THREADS=1 "$@"
}

# build-native.sh handles the temporary manifest and lock override.
# The build inside the spike is:
# cargo build --release --offline --locked -j 4 --features prepared-native
nixrun env CARGO_TARGET_DIR="$run/target" bash "$run/build-native.sh"

# The two commands run in order in runtime.sh.
nixrun "$run/target/release/s5" plan-native "$app/cam/samples/bracket.step" "$run/live"
nixrun env S5_SAMPLE=bracket S5_AFTER_DIR="$run/live" \
  S5_AFTER_CAMCHECK="$run/pinned-camcheck.json" \
  S5_VERIFY_NC="$run/pinned.nc" S5_VERIFY_DECODED_TRACE="$run/pinned.tsv" \
  "$pin" s5_after_camcheck --ignored --nocapture --test-threads=4

nixrun python "$run/strict.py"
nixrun /tmp/s5-run49v/receipts/s5-diagnostic verify-decoded-stock \
  "$run/live" "$run/native.tsv" "$run/strict-targets.json"

# capture.sh appends capture.rs temporarily, sets S5_CAPTURE_DIR, and runs:
# cargo test --offline --locked --release -j 4 -p chipwise-cam --lib \
#   engine::roughing::tests::run53_default_bytes -- --ignored --exact --nocapture
nixrun env CARGO_TARGET_DIR="$run/target" bash "$run/capture.sh" "$app" patched
nixrun env CARGO_TARGET_DIR="$run/target-base" bash "$run/capture.sh" "$run/base-src" base
nixrun python "$run/compare-bytes.py"
(cd "$app" && nixrun python scripts/generate-rust-feeds-fixtures.py --check)
```

The capture and focused tests shared the patched app target directory with the spike build. The base app had a separate target directory.

## Receipt hashes

All paths are relative to `/tmp/s5-run57v`.

| Receipt or helper | SHA-256 |
|---|---|
| `live/prepared-stream.json` | `91ff966b5fcd82834e757d976b8d7da85326a142f0ce9e4962280a4cf10f1d7e` |
| `live/prepared-audit.json` | `32411ebb1bbae6c95a8110abfcd3b5d4e2ec1c5455dcb0d08c55a871b8178353` |
| `live/native-coverage.json` | `1673e03dc3857e858d5b70a49c5ff8df0bc888941b7a5261c83235f9cab230d8` |
| `live/native-replay.json` | `d6fc59567e8a1b2d6a86d597c27db13bfb46e8ffff2bb7d8d7af0bd14a859f26` |
| `live/native.nc` | `303cb742589f4bf2b580d31a1f7253c8febcb641416390436e483bb86d831078` |
| `pinned-camcheck.json` | `c89efa6d6aff5aad94c7a0ac0ae9eef9bc5fb12c80cfd4ad90f5e51873ff10ae` |
| `pinned.nc` | `97881223a1614e22fbea31c0a488b505ccb94cf3c6bfa99e700031fcb416588d` |
| `native-motion-map.json` | `57312fbc860658c8a8a52f857dc8383750208d84cfb9992da191eb3e664349f6` |
| `strict-geometry.json` | `0868e57da5c3a3c39e37919b17cf1f2b12a49c7bc19e5ab4a43c160a7ac746fe` |
| `strict-stock.log` | `177462ebd9041b8f6e12ded64f38159454bc0efab34d58d90d00462b4b0262f9` |
| `capture.rs` | `6337663da547797d3ebc056ae145aef3aa6cc1bb24f4a2c8131ad3f498c4fd68` |
| `parity.json` | `29e09c1e0d015c0d44627b255a5a17c6499d63d9bd0ca01a1f192fc68fb7dad3` |
