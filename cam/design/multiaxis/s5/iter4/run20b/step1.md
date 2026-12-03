# S5 run 20b · Offline blend-start measurement

**STOP.** Zero of 504 in-scope refusal events certified a blend start with scheduled stay-down arrival. The continuation threshold was 252. The offline probe left the regated plan intact across all 18 Mold levels. The L11 pinch retains 9,473 cells, or 83.259 mm².

| Mold scope | Refusal events | Leads built | Lead chords certified | Exact stay-down ingress certified | Complete candidates certified | Residue under refused bodies (mm²) | Residue under chord-certified leads (mm²) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| L4 | 0 | 0 | 0 | 0 | 0 | 0.000 | 0.000 |
| L11 pinch | 114 | 6 | 4 | 0 | 0 | 71.780 | 1.705 |
| L12 | 390 | 2 | 0 | 0 | 0 | 192.595 | 0.000 |

The L11 refused bodies cover 8,167 pinch cells and the four chord-certified leads cover 194. The L12 bodies cover 21,913 residue cells, of which the kernel removed 8,723 (76.667 mm²). The two L12 trial leads cover 214 cells cleared by the kernel (1.881 mm²). The scheduled-certified footprint is zero on every level.

## Refusals

| Check | L11 pinch | L12 | Measured amount |
| --- | ---: | ---: | --- |
| Four-gap start beyond the selected predecessor's projected reach | 99 | 384 | Lower-bound gap excess 0.020–45.173 mm on L11 and 0.006–100.528 mm on L12 at the tested station. |
| Four-gap length still short after eight updates | 9 | 4 | The smaller of sampled ramp length and station interval fell short by 0.001–0.173 mm on L11 and 0.114–0.362 mm on L12. |
| Lead chord failed centre-domain or protected-stock check | 2 | 2 | Sampled outside-domain excursion 0.000031–0.000773 mm on L11 and 0.000898 mm on L12. Nominal protected overlap was 0.000026–0.000768 mm and 0.000898 mm respectively. |
| Body chord exceeded the normal engagement ceiling | 4 | 0 | The first failing chord exceeded the 50.130° ceiling by 0.370–0.870°. All lead chords passed on these four trials. |
| Exact stay-down route failed on the built leads | 6 | 2 | The reverse routes had 4.940–13.617 mm uncleared on L11 and 10.007 mm on L12. The direct-connector trials had 4.915–10.970 mm and 7.489 mm uncleared respectively. |

The rows for exact stay-down failure overlap the chord rows. On all eight built trials the scheduled checker accepted only after changing the route and replaying a partial cut prefix. The nominal-radius planning raster found zero removal on the proposed reverse routes. Its inflated capsule measured 0.047–0.050 mm of stock overlap on those routes, and scheduled replay refused them. None of the eight reached departure certification.

All 504 measured bodies were loaded on their first chord when tested without the wall-end trim. The recorded Fn geometry therefore had zero incoming arclength before the splice, and all eight constructed leads used the backward-tangent continuation. This result applies to that continuation and the tested predecessor match. Independently, the current scheduled pose was already above the cut plane in 226 events and failed the inflated endpoint-clearance check at depth in another 274. A positive-length stay-down route includes that same endpoint in its swept capsule. Only four events began at depth with a pose that passed the stock-clearance check.

## Residue and timing

These are the regated schedule timings. The offline probes emit no motion into the schedule. All 18 exported levels matched the regate across the 13 serialized motion, annotation and transfer fields checked by the run 20t comparison script. [Run 20w timing receipts](../run20w/levels.csv), [Run 20t path comparison](../run20t/check_paths.py)

| Mold scope | Regated residue (mm²) | Kernel residue (mm²) | Regated posted exact-stop (s) | Regated replay blended (s) | Kernel posted exact-stop (s) | Kernel replay blended (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| L4 | 66.823 | 0.000 | 6.958 | 1.979 | 24.712 | 8.904 |
| L11 | 344.962 | 170.886 | 470.207 | 173.988 | 419.056 | 218.196 |
| L12 | 209.153 | 122.625 | 387.056 | 159.581 | 337.281 | 180.461 |
| Whole schedule | 782.323 | 350.271 | 2120.238 | 795.855 | 1712.605 | 872.584 |

## Measurement

The probe replayed all 18 Mold levels in schedule order from `target/s5/mold` with the run 15d Mold post model. Both experimental planner flags were unset. A copied planner and a private profile received each open preparation refusal with the exact requested reason. The copy retained the live stock, the emitted path and the incoming scheduled columns at that refusal. The probe discarded the copy after recording the result. A shortened preparation attempt was tested on its original contour so the wall-end trim could not make a candidate pass. Repeated attempts represent the schedule and are part of the denominator.

The probe picked the nearest already-emitted cut on the cleared side of the first loaded chord. It used the contiguous cutting span containing the match as Fp and took nearest chord projections in forward order along that span. Either direction along the span was available to the probe. Blend weight was the quintic smoothstep. Both its station interval and its chordal length had to reach four times the maximum matched gap. The first true-radius live chord supplied the splice station and the climb tangent. Any planning-clear prefix supplied Fn stations where available. For a prefix shorter than the needed ramp the probe tried a backward tangent continuation and still applied the legal chord check to the resulting lead. The candidate kept every loaded body chord. The projection deficit is a lower bound at the tested ramp length for the selected predecessor and continuation. Different predecessor spans or a different legal continuation would require their own measurement.

The regular front certificate checked the lead and body in live-stock order. The stay-down check used the chronological independent section and posted column replays. It tried the exact reverse path to the Fp station and a direct connector to the matched Fp chord followed by travel on that chord. An arrival check that substituted another route or an axial arrival did not certify the proposed stay-down ingress. A candidate that reached the departure check could use an already-clear end or try an exact retrace after replaying its own cut. A blocked end disc also blocks any positive-length reverse capsule starting at that pose.

The residue column is a union of final replay cells in the true-radius sweep of the body or lead. It measures exposed residue under the geometry. The L11 denominator includes a refusal if its body sweep touches at least one cell of the frozen 9,473-cell pinch. L11 area measurements are restricted to those cells. The L4 and L12 scopes use the full section. Individual footprints overlap. [Per-refusal data](refusals.csv), [Residue measurement](measure.py)

## Reproduction

From the worktree root, copy the S5 crate to a scratch directory, apply the diagnostic patch there and build with the project toolchain. The patch adds a trace hook that runs the experiment on a copy of the planner state. [Offline probe patch](probe.patch)

```bash
source_dir="$PWD"
run_dir="$source_dir/cam/design/multiaxis/s5/iter4/run20b"
study=$(mktemp -d /tmp/s5-run20b.XXXXXX)
cp -r cam/spikes/s5-front/{src,Cargo.toml,Cargo.lock} "$study/"
git -C "$study" apply "$run_dir/probe.patch"
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
nix develop ~/src/github.com/gardnervickers/chipwise -c \
  cargo build --manifest-path "$study/Cargo.toml" --release --offline -j 8
env -u S5_VARIABLE_FRONT -u S5_WALL_LEADS S5_MEASURE_BLEND_LEVELS=4,11,12 \
  S5_TRACE_WALL_LEAD_STARTS=1 \
  S5_POST_MODEL="$source_dir/cam/design/multiaxis/s5/iter4/run15d/mold/after-camcheck.json" \
  timeout 1200 "$study/target/release/s5" plan target/s5/mold "$study/mold" \
  --fronts wavefront > "$study/plan.log" 2>&1
baseline=/tmp/s5-run20w/regate/wavefront-mold
python3 "$run_dir/../run20t/check_paths.py" "$baseline" "$study/mold"
python3 "$run_dir/measure.py" target/s5/mold "$baseline/residue-data" \
  "$study/plan.log" "$study/refusals.csv"
```

The retained run receipts are under `/tmp/s5-run20b-probe`. The seven focused wavefront tests passed and one frozen-dump test was ignored.
