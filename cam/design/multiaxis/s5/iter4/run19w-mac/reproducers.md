# S5 run 19b · reproducers in priority order

Use source `4605c8c2`, the frozen level dumps, and the checked-in run 15d posted models. The isolated commands preserve the dump and run the same planner with one thread. The timeout belongs to the driver and preserves the trace when the planner keeps running. An isolated level can be compared on the section. Production replay needs the complete STEP operation schedule.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
spike=cam/spikes/s5-front
nix develop --offline -c cargo build --release --offline -j 6 \
  --manifest-path "$spike/Cargo.toml"
s5="$PWD/$spike/target/release/s5"
dumps=${S5_DUMPS_ROOT:-"$PWD/target/s5"}
models="$PWD/cam/design/multiaxis/s5/iter4/run15d"
trial=$(mktemp -d /tmp/s5-run19b.XXXXXX)

repro_one() {
  local sample=$1 level=$2
  local in="$trial/$sample-l$level/input" out="$trial/$sample-l$level/output"
  mkdir -p "$in" "$out"
  ln -sf "$dumps/$sample/level-$level.json" "$dumps/$sample/summary.json" "$in/"
  S5_TRACE_SOLVED_FIELD=1 S5_POST_MODEL="$models/$sample/after-camcheck.json" \
    python3 - "$s5" "$in" "$out" > "$out/trace.log" 2>&1 <<'PY'
import subprocess
import sys

s5, inputs, output = sys.argv[1:]
try:
    status = subprocess.run([s5, "plan", inputs, output, "--fronts", "wavefront"],
                            timeout=45).returncode
except subprocess.TimeoutExpired:
    print("Stopped by the 45-second driver timeout", flush=True)
    status = 124
raise SystemExit(status)
PY
  local status=$?
  if [ "$status" -eq 0 ]; then
    "$s5" compare "$in" "$out" --levels "$level"
  else
    tail -n 20 "$out/trace.log" | cut -c1-160
    return "$status"
  fi
}
```

## 1. Manifold L5 and L6 repeat a certified exterior front

Run `repro_one manifold 5` or `repro_one manifold 6`. The exterior right wall in region 0 reaches the field/commit loop. At L5, raw contour endpoints are (108.341, 2.313) and (108.341, 71.685) mm. Three trials recur byte for byte, and the selected trial remains 72.984 mm at 7.0° peak and isovalue 0.32696014. A long L5 trace recorded 294 complete cycles. The whole schedule emits L0–L4 before repeating on L5. Each isolated level repeats under the same driver. **Corpus coverage:** none of the 13 base coupons repeated this way. All 13 returned a level artifact. [Trace geometry](manifold/l5-repeated-front.svg)

## 2. Mold L11 cannot propagate from the oblong slot entry

Run `repro_one mold 11`. In region 2 the 28-chord slot descent passes replay to Z −8.400 mm. Field admission then reports `active component has no cleared centre at its boundary` at (87.785, 19.678) mm. The 1.530 mm-wide centre region has zero cleared four-neighbours at the 1.500 mm lattice pitch. The planner patch measures 55.934 mm². **Corpus coverage:** e-one-boss reproduces the same admission rejection on one component. g-narrow-channel exercises a linear entry and leaves residue with zero solves, which is a related case. The retained c-round-pocket seeds its field from the spiral. [L11 slot residue](mold/l11-kernel-wavefront-residue.png)

## 3. Short-front selection leaves large exterior patches

Run `repro_one bracket 4`. In the exterior band the trial at 0.18504100 certifies 135.365 mm with 21° peak. The trial at 0.83578225 is closer to aim at 47° and certifies 20.806 mm. Selection sends it to the 36 mm continuation check. Exact-wall cleanup and merging fail at component seed (48.708, −3.472) mm. The largest Bracket L4 planner patch is 277.655 mm². The independent comparison leaves 243.501 mm² versus kernel zero.

Run `repro_one mold 11` for the same continuation branch with two walls. The first rejected exterior component selects 4.463 mm at 9.5° near (117.196, 85.998) mm. The largest nearby family of failed tips leaves a 917.024 mm² planner patch in region 0, centred near (54.703, 38.859). Manifold L5’s right lobe also hits the branch at 18.757 mm / 21.5°, (58.252, 36.141). **Corpus coverage:** b-convex-band and l-asymmetric-skin reproduce the stop string with zero independently measured residue. c-round-pocket, e-one-boss, f-two-bosses, h-bottleneck and j-reserved-bore reproduce the same branch with positive residue. [Bracket L4 comparison](bracket/l4-kernel-wavefront-residue.png) · [Mold L11 comparison](mold/l11-kernel-wavefront-residue.png)

## 4. Manifold L5 left lobe cannot start a closed lap

Run `repro_one manifold 5` and read the early trace before the exterior repetition. At isovalues 0.43272480, 0.21636240 and 0.05409060 closed-pass preparation returns `closed front has no certified full lap with cleared leads`. The last error is at (25.107, 28.856) mm. The right lobe separately exceeds the normal engagement ceiling of 50.130° at (61.753, 46.975) on 0.33043024 before accepting a short 18.757 mm trial. **Corpus coverage:** d-off-centre-rectangle and i-funnel reproduce the closed-lap error. f-two-bosses exercises multiple entries but stops at short-front continuation in this build. [Lobe stop locations](manifold/l5-repeated-front.svg)

## 5. Mold thin refinements return without floor cutting

Run `repro_one mold 8` for a minimal no-solve case. Its level completes with zero Poisson solves and 21.366 mm² reachable residue against kernel zero. `repro_one mold 5` records a left-side engagement rejection at (83.806, 54.936) mm with isovalue 0.04849585. `repro_one mold 7` records the 50.130° normal ceiling recheck at (83.026, 54.930) mm after two approach failures. The full production replay below identifies seven missing kernel floors. **Corpus coverage:** k-one-pass-skin and g-narrow-channel exercise zero-solve residue. c-round-pocket also exercises the normal ceiling rejection. The rotated entry shape and left-side rejection on Mold L5 did not recur as a terminal stop in the 13 base coupons. [Per-level floor and residue checks](remaining-levels.md)

```sh
out="$trial/mold-posted-wavefront"
S5_POST_MODEL="$models/mold/after-camcheck.json" \
  "$s5" plan "$dumps/mold" "$out" --fronts wavefront
S5_SAMPLE=mold S5_AFTER_DIR="$out" nix develop --offline -c \
  cargo test --release --offline -j 6 -p chipwise-cam --lib \
  s5_after_camcheck -- --ignored --nocapture
```

The test writes `after-camcheck.json` before the assertion. Look for `baseline_level_stock[n].floor_cut` true and `level_stock[n].floor_cut` false on L4, L5, L7–L10 and L14. [Mold replay results](focus.md#mold-l11)

## 6. Mold L11 east-wall chord fails geometric certification

Run `repro_one mold 11`. At the region 0 east wall, Poisson levels 0.32526491, 0.16263246 and 0.04065811 all reach the combined `centre-domain or protected-stock chord limit` at X 118.335 mm. The last witness is Y 72.561 mm. The existing trace leaves the two geometric subchecks unresolved. **Corpus coverage:** no terminal gap with this reason appeared in the 13 base coupons. [East-wall toolpath](mold/l11-patched-wavefront.png)

## 7. Bracket L0 crossing gate and L3 planar clearance

Run `repro_one bracket 0` for X. The outside bands yield 26 same-family crossing pairs. All seven Bracket levels fail X, with 77 pairs over the schedule. **Corpus coverage:** c-round-pocket and l-asymmetric-skin each reproduce three same-family crossings. [L0 machinist comparison](bracket/l0-patched-wavefront.png)

Run `repro_one bracket 3` for planar clearance after certification. Incoming chord 3201 at floor Z −12.600 mm is a fed link from (116.398, −4.229) to (117.053, −3.494) mm. Its certificate records a zero margin. Independent replay counts one uncleared link at the 0.050 mm margin. The full production replay measures zero contact moves. **Corpus coverage:** the thirteen base wavefront coupon comparisons did not reproduce an independent uncleared-link count. [L3 kernel and wavefront view](../../../../../../target/run19w/bracket/wavefront/bracket-level-3-before-after.png), also generated by the isolated command.

## 8. Patched control drops Manifold L5 cuts during final stock replay

Run the complete default schedule with the same physical model.

```sh
out="$trial/manifold-posted-patched"
S5_POST_MODEL="$models/manifold/after-camcheck.json" \
  "$s5" plan "$dumps/manifold" "$out"
S5_SAMPLE=manifold S5_AFTER_DIR="$out" nix develop --offline -c \
  cargo test --release --offline -j 6 -p chipwise-cam --lib \
  s5_after_camcheck -- --ignored --nocapture
```

The first L5 omission is source chord 2757 from (32.743, 48.141) to (32.986, 48.589) mm. Final certification rejected three chords for climb or engagement and 24 for lack of a subsequent certified arrival, totalling 12.892 mm. **Corpus coverage:** the planar coupons lack the posted schedule and cannot exercise this gate. [Kernel and patched residue views](manifold/l5-kernel-patched-residue.png)
