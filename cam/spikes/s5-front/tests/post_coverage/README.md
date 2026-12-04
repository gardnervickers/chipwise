# Posted cut coverage

Run the coverage gate on the same frozen spike binary and fixtures as the metric runs. `S5_TRACE_CUT_COVERAGE=1` adds the original planned source IDs and destination indices to the final successfully selected scheduling attempt without changing the motion.

Run the coupon test with a posting model. The ordinary section-only coupon evaluator does not exercise scheduled posting. The Rust verifier lowers each exported fixed-axis coupon through the pinned LinuxCNC post and independently decoded replay. The existing coupon posting model encloses the frozen stock polygon in a world-aligned rectangular blank. This can add material outside a rotated polygon. The resulting test exercises posting on that synthetic stock input. The ordinary section coupon twin still measures the same-geometry orientation change.

```sh
coverage=cam/spikes/s5-front/tests/post_coverage
camcheck=/private/tmp/chipwise-run20b-perf/cam-target/release/deps/chipwise_cam-fb661380b5ec815f
XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache nix develop -c python3 "$coverage/build_coupon_post.py" "$camcheck" /private/tmp/s5-coupon-post
python3 "$coverage/audit.py" --stage coupons --spike /path/to/frozen/s5 \
  --coupon-poster /private/tmp/s5-coupon-post --extra-fixtures /path/to/t-and-u-fixtures \
  --out /private/tmp/s5-cut-coverage
```

For a local Cargo release test build, use `build_coupon_post.py --local-build`
with the `release/deps/chipwise_cam-*` executable and its Cargo build metadata.
The builder selects the libraries recorded for that executable.

The default-path acceptance gate runs all 64 wavefront twins with bites
disabled and returns a failing status if any cut is missing from the decoded
program. It also accepts the pinned t/u fixture directory when those coupons
are outside the worktree.

```sh
python3 cam/spikes/s5-front/run16.py posted-coupon-twins --bin /path/to/frozen/s5 \
  --coupon-poster /private/tmp/s5-coupon-post --coupon-dir /path/to/t-and-u-fixtures \
  --out /private/tmp/s5-default-posted-coupons
```

Add `--link-choice` to audit `S5_LINK_CHOICE=1` with bites still disabled.

The level tracker runs the same strict verifier on Auto's full frozen coupon
archive. The family comparison includes posting when it runs Auto coupons.
Use `posted-coupons` to run the posting gate by itself.

```sh
python3 cam/design/multiaxis/s5/iter4/run22L6/compare_families.py \
  --suite posted-coupons --binary /path/to/frozen/s5 \
  --coupon-poster /path/to/s5-coupon-post --coupon-archive /path/to/run20w \
  --scratch /tmp/s5-tracker-posted --output /tmp/s5-tracker-receipts
```

For samples, collect both flags with `S5_TRACE_CUT_COVERAGE=1`. Run the cached production camcheck for cut coverage and a measured-only posted trace for any exact removal-free fed replays. Then audit those receipts without planning again.

```sh
python3 "$coverage/audit.py" --stage samples --spike /path/to/frozen/s5 \
  --camcheck "$camcheck" --existing-sample-root /path/to/schedule-runs \
  --timed-trace-root /path/to/decoded-traces --out /private/tmp/s5-cut-coverage
```

The sample root contains `flag-off/<sample>/` and `flag-on/<sample>/`. The trace root contains `<sample>/<mode>/candidate.tsv` with the Run 34c decoded origin columns. To run sample planning and pinned camcheck here, replace `--existing-sample-root` with `--sections` pointing to the frozen dump root.

Every nondegenerate source cut must keep its exact endpoints in the exported path. The only non-cut intent the test accepts is an identical, explicitly certified removal-free fed replay. The test verifies that the fed move itself survives NC decoding. It accounts separately for degenerate inputs and for sample chords merged collinearly during reconstruction. Each nonempty missing-source list, planner omission count, or missing-NC list fails. Historical omissions are reported as failures even for an unchanged baseline. Output receipts preserve planner witnesses and decoded endpoint errors.
