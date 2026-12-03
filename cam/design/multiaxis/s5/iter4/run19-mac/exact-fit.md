# S5 run 20a · exact-fit cutter refusal

## Width and shared planner checks

The planner refuses an enclosed cavity when its signed width clearance
`width − 2R` lies strictly between `−2 · EXACT_FIT_BAND · R` and
`+2 · EXACT_FIT_BAND · R`, with `EXACT_FIT_BAND = 2e-4`. At a 6 mm
cutter radius this is 1.2 µm per side, or 2.4 µm on the full width.

`plan/exact_fit.rs` takes enclosed cavities from the protected-wall holes
and includes their protected islands. It measures the cavity width as
the diameter of the largest inscribed disc. The code erodes the polygon
in cutter-radius units at each band limit, then bisects the offset for
cavities inside the band. The offset uses an eight-decimal grid in those
units and a two-grid-unit allowance at the band boundaries so a collapsed
inset at equality is treated as outside the strict band. The measured
clearance is independent of the entry heading and is reported in units
of `R`, with its sign. The measurement applies to the entire enclosed
cavity. A narrow throat within a broader cavity still uses the existing
chord and wall checks.

Previously, `reuse_entry → entry_sweeps → Planner::legal` tested centre-domain
containment, protected-wall distance and depth. A degenerate centre line
could be accepted by those checks. Elsewhere, `Field::can_reach` tested
whether a disc around any legal centre could cover each stock sample.
The shared field now checks exact-fit membership in `Field::legal`, and
`reuse_entry` refuses a source entry before appending motion. Fine residue
records the uncut area as an `exact_fit` gap even when the supplied centre
domain is empty. Existing reach and chord checks handle geometries outside
the band.

Default uses `reuse_entries → reuse_entry`. Wavefront uses
`clear_wavefront → replay_wavefront_entries → replay_entry_only → reuse_entry`.
Its other route to stock, `clear_wavefront → poisson::Grid::new`, also
checks the shared `Field::legal` when admitting grid points and edges.

**Adaptive kernel owner.** Carry-over rule 4, “an exact-fit tool is refused,”
now means a signed radial clearance band of `2e-4 R` per side. Apply it to
both signs and record the measured clearance when refusing the cutter.

## Coupon results

The `exact_fit_slot_refuses_both_signs_of_clearance` test in
`plan/tests.rs` checks both planners on the base and on test-built widths
`2R ± 0.5 · band`. It verifies material removal at `2R + 3 · band`,
checks ordinary unreachable stock at `2R − 3 · band`, and tests both band
limits. Here `band = EXACT_FIT_BAND · R`. The independent reach-oracle
test still measures geometric reach to the original centre line.

| Variant | Default | Wavefront | Uncut reachable area (mm²) |
|---|---|---|---:|
| base | Exact-fit refusal | Exact-fit refusal | 641.25 |
| rotate | Exact-fit refusal | Exact-fit refusal | 641.25 |
| shift | Exact-fit refusal | Exact-fit refusal | 641.25 |
| mirror | Exact-fit refusal | Exact-fit refusal | 641.25 |
| double | Exact-fit refusal | Exact-fit refusal | 2565.00 |
| wall-plus | Exact-fit refusal | Exact-fit refusal | 641.25 |
| wall-minus | Exact-fit refusal | Exact-fit refusal | 641.25 |
| dump | Exact-fit refusal | Exact-fit refusal | 641.23 |

All 16 plans returned and emitted zero path points. The nominal, transformed
and wall-offset twins measured within 0.0000001 R of zero clearance.
The dump measured approximately −0.0000099 R in both planners.
`run16.py coupon-twins` now requires the measured gap, an empty path and
a successful tagged replay for every variant of this coupon.

## Path identity and posted replay

The release baseline was built with the branch clean at `63d65101`. The
comparison uses `run16.py`’s `canonical_path` to compare the serialized
motion and annotations byte-for-byte. All 136 other coupon plans per
planner and all 37 default sample levels matched. Gap and fallback records
also matched. All 288 coupon plans and tagged replays completed. The
sample plans use the same posted machine models from run 15d.

| Sample | Reachable residue, spike / kernel (mm²) | Posted cycle, spike / kernel (s) | Omitted cut chords |
|---|---:|---:|---:|
| Bracket | 33.42 / 46.20 | 472.06 / 1342.30 | 0 |
| Manifold | 1492.22 / 954.45 | 1843.61 / 2601.60 | 27 |
| Mold | 762.08 / 350.27 | 2591.02 / 1720.45 | 0 |

Production `CuttingQuality` reports zero engaged fed links and zero
wrong-direction motion on all three. Posted replay reports zero rapid
collisions and omitted entry chords. The Manifold level 5 omissions are
identical to the baseline and still fail the omitted-chord assertion.
The three `s5 compare` runs completed. The posted `CycleSplit` and
`CuttingQuality` receipts matched the baseline byte-for-byte.
The final sample plans matched every input field used by the posted
replay. The receipts are under `/private/tmp/s5-run20a/replay`.
Offline Cargo lacked the vendored `haecceity` dependency, so replay used
the archived release `s5_after_camcheck` executable inside the project
Nix shell. Its production source and STEP inputs matched this checkout.

## Reproduction

Build the release spike in the project Nix shell with offline Cargo
and six build jobs. Set `XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache`,
`RAYON_NUM_THREADS=1` and `RUST_TEST_THREADS=1`. Generate the corpus with
`s5 coupons generate`, then use `run16.py coupon-twins --coupon-dir <corpus>`
with `--fronts default` and `--fronts wavefront`. The runner generates all
seven twins with `s5 coupons twins`. This run's receipt root is
`/private/tmp/s5-run20a`.

The added executable lines had zero matches for the six fixture
literals, fixed level or depth predicates, or numeric coordinate tuples.
The coupon name occurs only in the runner's expected-result check.
