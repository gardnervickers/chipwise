# S5 run 21 · reproducers in priority order

Use release source `f74945ad`, the frozen Oracle level dumps and the run 15d posted models. The isolated command runs the same 45-second driver as 19b. Exit 124 preserves whatever trace was emitted before the bound. Production camcheck needs a complete STEP schedule. The Bracket prefix replay used an explicit empty L6 placeholder in the receipt directory.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
spike=cam/spikes/s5-front
nix develop --offline -c cargo build --release --offline -j 6 \
  --manifest-path "$spike/Cargo.toml"
s5="$PWD/$spike/target/release/s5"
dumps=${S5_DUMPS_ROOT:-/Users/gardnervickers/.claude/worktrees/chipwise-36d652456c/chipwise-s5-oracle/target/s5}
models="$PWD/cam/design/multiaxis/s5/iter4/run15d"
trial=$(mktemp -d /tmp/s5-run21.XXXXXX)

repro_one() {
  local sample=$1 level=$2 status=0
  local in="$trial/$sample-l$level/input" out="$trial/$sample-l$level/output"
  mkdir -p "$in" "$out"
  ln -sf "$dumps/$sample/level-$level.json" "$dumps/$sample/summary.json" "$in/"
  S5_TRACE_SOLVED_FIELD=1 S5_POST_MODEL="$models/$sample/after-camcheck.json" \
    python3 - "$s5" "$in" "$out" > "$out/trace.log" 2>&1 <<'PY' || status=$?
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
  if [ "$status" -eq 0 ]; then
    "$s5" compare "$in" "$out" --levels "$level"
  else
    tail -n 20 "$out/trace.log" | cut -c1-160
    return "$status"
  fi
}
```

For the whole-schedule replay, run the same driver over all levels and retain the resulting receipt even when the replay assertion fails.

```sh
repro_schedule() {
  local sample=$1 bound=$2 out="$trial/$1-posted-wavefront"
  S5_TRACE_SOLVED_FIELD=1 S5_POST_MODEL="$models/$sample/after-camcheck.json" \
    python3 - "$bound" "$s5" "$dumps/$sample" "$out" <<'PY' || return $?
import subprocess
import sys

bound, s5, inputs, output = sys.argv[1:]
try:
    status = subprocess.run([s5, "plan", inputs, output, "--fronts", "wavefront"],
                            timeout=int(bound)).returncode
except subprocess.TimeoutExpired:
    status = 124
raise SystemExit(status)
PY
  S5_SAMPLE="$sample" S5_AFTER_DIR="$out" nix develop --offline -c \
    cargo test --release --offline -j 6 -p chipwise-cam --lib \
    s5_after_camcheck -- --ignored --nocapture
}
```

Run 21 used the cached release camcheck executable from 19b because the production sources are identical and the vendor path needed for an offline rebuild is absent here. The [Bracket report](bracket.md) records the replay scope and timing repetitions. Status labels describe the sample evidence. Coupon-and-twin qualification belongs to the separate run.

## Bracket L6 finishes after the watchdog and loses three posted chords

Run `repro_one bracket 6`. The 45-second isolated trace first reaches `certified wavefront removes no live stock cells` at (−1.002, 0.002) mm. The northwest exact-wall candidate also repeatedly reports `minimum three-point cutting radius` at (−4.086, 76.648) mm. The successful Poisson trials vary across the trace. Run `repro_schedule bracket 180` to obtain L6 and its posted audit. L6 took 48.565 s at the minimum of three full runs versus 1.908 s in 19b.

The full replay reports three missing exported cut chords on L6 at Z −19.800 mm, numbered 3645, 3646 and 3648. Their start XYs are (−4.087671, 76.634124), (−4.087670, 76.634128) and (−4.085712, 76.647697) mm. Each chord's endpoints round to the same four-decimal XY. The receipt separately records zero source omissions and four independent uncleared links, first at (119.135, −6.227) mm. Posted fed-link contact, wrong-direction cutting and rapid collisions are all zero. The L6 crossing count rose from 4 to 23. The 19b receipt had zero omitted chords.

## Mold L11 takes longer and the oblong slot still cannot seed a front

Run `repro_one mold 11`. The first field admission failure is `active component has no cleared centre at its boundary` at (87.784, 19.678) mm. The isolated driver reaches 45 seconds. The 180-second follow-up returns all source entry chords and leaves 475.312 mm² reachable versus 947.417 in 19b and 170.886 in the kernel. The slot planner patch is 55.898 mm² versus 55.934 in 19b. The largest bay patch falls from 917.024 to 340.822 mm². Run 21 records 232 solves versus 64 and 91 short-pass fallbacks. Independent uncleared links rise from one to 28, first at (119.818, 22.145) mm.

The 19b east-wall `centre-domain or protected-stock chord limit` witness at (118.335, 72.561) does not recur in the extended isolated trace. The run 21 east-wall trace instead rejects sustained right-side cutting near (119.397, 73.524) and (119.373, 26.997) mm. This resolves the old witness on this section while leaving the east-wall continuation gap observable. [Isolated residue comparison](mold-l11-wavefront-19b-21.png)

## Manifold L5/L6 return and still leave both lobes

Run `repro_one manifold 5` and `repro_one manifold 6`. The 19b exterior repeat is absent. The right edge now exits with `certified wavefront removes no live stock cells` at (108.514, 37.000) mm on L5 and (108.515, 37.000) mm on L6. Both levels return in the 45-second driver. The first stop is `closed front has no certified full lap with cleared leads` in the right lobe near (59.041, 45.152) mm. The left-lobe rejection remains near (25.107, 28.856) mm on L5. The two isolated paths leave 1512.009 and 1511.991 mm² reachable. Each has a 1383.609 mm² planner patch around the lobes. [Trace and residue comparison](manifold-l5-wavefront-19b-21.png)

## Mold thin floors improve and three cuts fail the final stock recheck

Run `repro_schedule mold 320`. The production receipt has cuts on L4, L5, L8 and L9, four floors missing in 19b. L7, L10 and L14 still lack horizontal cutting. The test writes its receipt before reporting these failures. `repro_one mold 5`, `repro_one mold 7` and `repro_one mold 8` isolate the thin sections. [Floor and residue table](remaining-levels.md)

The same replay records three new source cut omissions. The L11 witness is chord 24080 from (42.598, 58.507) to (43.080, 58.060) mm. The L12 witnesses are chords 16262 and 16269 from around (50.028, 60.395) and (50.029, 60.339) mm respectively. All three report `climb_or_engagement_recheck`. The independent section metrics remain useful for comparing the planned paths. [Production results](focus.md#mold)

L5 left 37.608 mm² reachable after 8 solves and first stopped on `Poisson level had no legal contour` at (84.022, 54.137) mm. L7 left 28.670 mm² reachable after 8 solves and first stopped on `Poisson level had no legal contour` at (84.788, 53.106) mm. L8 left 0.000 mm² reachable after 2 solves and first stopped on `closed front has no certified full lap with cleared leads` at (81.809, 51.998) mm.

## Bracket L0 crossings remain and the L3 uncleared-link witness clears

Run `repro_one bracket 0` for the crossing class. The schedule counts 53 same-family crossing pairs on L0 versus 26 in 19b, and 141 over all levels versus 77. Run `repro_one bracket 3` for independent planar replay. The scheduled L3 path has zero uncleared links in run 21, versus one at (116.398, −4.229) mm in 19b. The L6 independent witnesses are listed above.

## Bracket L4 clears the short-front patch

Run `repro_one bracket 4`. The 19b short-front continuation stop no longer occurs in the L4 trace. The isolated run leaves 0.000 mm² reachable versus 243.501 in 19b and kernel zero. The short-front implementation and fallbacks changed. The L4 result clears the old residue witness while other exterior sections still leave patches. [19b and run 21 residue](bracket-l4-wavefront-19b-21.png)

## Patched control still drops Manifold L5 cuts

Run the complete schedule in the default mode with the same physical model.

```sh
out="$trial/manifold-posted-patched"
S5_POST_MODEL="$models/manifold/after-camcheck.json" \
  "$s5" plan "$dumps/manifold" "$out"
S5_SAMPLE=manifold S5_AFTER_DIR="$out" nix develop --offline -c \
  cargo test --release --offline -j 6 -p chipwise-cam --lib \
  s5_after_camcheck -- --ignored --nocapture
```

The run 19b witness is source chord 2757, from (32.743, 48.141) to (32.986, 48.589) mm. In 19b, three chords failed the climb or engagement recheck and 24 then lacked a certified arrival, totalling 27 chords and 12.892 mm. Run 21 again has 27 source cut omissions, with the first at chord 2757 from (32.743, 48.141) to (32.986, 48.589) mm. The first omission is a `climb_or_engagement_recheck`. The 3/24 reason split and 12.892 mm total also match 19b.

## Scope and diff audit

Compared with `f74945ad`, run 21 adds reports, a marker and three comparison images. The source diff is empty. Grepping the added source diff for fixture literals `114`, `84`, `104`, `74`, `8.4`, `16.8`, level indices and XY literals returned no matches. The report matches are measurements and reproducer arguments. All 37 Oracle dump levels match the run 19b input copies. No coupon runs were performed in this worktree for run 21.
