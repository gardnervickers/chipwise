# S5 run 19a reachable-residue map

The Run 18 scheduled harmonic-trial paths leave **5,641.910 mm²** on Manifold and **1,327.069 mm²** on Mold. Five Manifold regions around the central boss account for **5,182.664 mm²**. The kernel clears most of each lobe and leaves a combined **842.625 mm²** within those footprints. On Mold, three island-to-wall funnel regions account for **1,050.196 mm²**. The kernel leaves **265.878 mm²** in those footprints after working in from the wide ends.

Omitting `--fronts` in the CLI runs a different harmonic configuration. On the frozen sections, **plain default** leaves **1,434.999 mm²** on Manifold and **762.082 mm²** on Mold. With the production schedule model, **posted-model default** leaves **1,492.225 mm²** and **762.082 mm²** respectively. The scheduled harmonic-trial results reproduce all Run 18 path, tag, transfer and gap records on the 37 levels. The report carries all three measurements and uses the named Run 18 result for coupon selection, with a fourth coupon for the large default boss-wall corner class. [Run 18](../run17-mac/run18.md)

## Posted production replay

Cycle and non-cutting seconds come from production `CycleSplit`. The posted gate used production `CuttingQuality` for wrong direction and engaged links, plus stock replay for rapid, omission, entry and level coverage checks. Manifold posted-model default emitted a receipt with **27 omitted cut chords on level 5**, then failed the existing assertion. The other five focused replay runs passed all posted gates. The empty Mold level 16 has no kernel or candidate posted motion. Air cut is the production diagnostic cut distance in air. [Production receipts](residue/posted-replay.json)

| Sample | Kernel cycle / non-cut s | Scheduled cycle / non-cut s | Posted-default cycle / non-cut s | Air cut mm, kernel / scheduled / posted default | Scheduled / posted-default gates |
| --- | ---: | ---: | ---: | ---: | --- |
| Bracket | 1342.299 / 622.617 | 472.057 / 95.855 | 472.057 / 95.855 | 677.5 / 719.8 / 719.8 | all zero / all zero |
| Manifold | 2601.596 / 844.841 | 1984.544 / 140.283 | 1843.606 / 317.079 | 1960.0 / 382.5 / 445.8 | all zero / 27 omitted cut chords |
| Mold | 1720.449 / 542.651 | 1407.018 / 223.539 | 2591.023 / 348.619 | 767.7 / 359.3 / 594.9 | all zero / all zero |

## Per-level residue

All areas are mm². “Shared” counts cells left by both paths on the same section. Per level, patched-only residue is the patched value minus shared, and kernel-only residue is kernel minus shared. A signed Δ is patched minus kernel. Plain default uses the frozen sections. The posted-model default column uses the same schedule model as the trial. Its Manifold area comes from the plan recorded before the posted omission check.

### Bracket

| Level | Kernel | Default | Default Δ | Default shared | Posted-model default | Scheduled trial | Trial Δ | Trial shared |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 17.262 | 11.145 | -6.117 | 11.145 | 11.145 | 11.145 | -6.117 | 11.145 |
| 1 | 14.959 | 11.145 | -3.814 | 11.145 | 11.145 | 11.145 | -3.814 | 11.145 |
| 2 | 13.975 | 11.136 | -2.839 | 11.101 | 11.136 | 11.136 | -2.839 | 11.101 |
| 3 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| 4 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| 5 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| 6 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| **Total** | **46.195** | **33.425** | **-12.771** | **33.390** | **33.425** | **33.425** | **-12.771** | **33.390** |

### Manifold

| Level | Kernel | Default | Default Δ | Default shared | Posted-model default | Scheduled trial | Trial Δ | Trial shared |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 40.289 | 282.111 | 241.822 | 39.647 | 326.021 | 355.465 | 315.176 | 39.656 |
| 1 | 2.549 | 5.924 | 3.375 | 2.505 | 5.924 | 19.626 | 17.077 | 2.549 |
| 2 | 184.535 | 283.799 | 99.264 | 183.911 | 283.799 | 1054.898 | 870.363 | 183.911 |
| 3 | 190.696 | 224.033 | 33.337 | 186.847 | 224.033 | 1058.256 | 867.560 | 190.072 |
| 4 | 22.931 | 28.011 | 5.080 | 22.307 | 28.011 | 28.011 | 5.080 | 22.307 |
| 5 | 154.793 | 194.115 | 39.322 | 151.611 | 207.448 | 1030.087 | 875.294 | 154.793 |
| 6 | 188.288 | 193.966 | 5.678 | 173.443 | 193.948 | 1047.357 | 859.069 | 188.288 |
| 7 | 170.367 | 223.040 | 52.673 | 165.428 | 223.040 | 1048.210 | 877.843 | 170.367 |
| 8 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| 9 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| 10 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| 11 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| **Total** | **954.448** | **1434.999** | **480.551** | **925.699** | **1492.225** | **5641.910** | **4687.462** | **951.943** |

### Mold

| Level | Kernel | Default | Default Δ | Default shared | Posted-model default | Scheduled trial | Trial Δ | Trial shared |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| 1 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| 2 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| 3 | 47.294 | 147.208 | 99.914 | 47.294 | 147.208 | 160.778 | 113.484 | 47.294 |
| 4 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 18.053 | 18.053 | 0.000 |
| 5 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 6.688 | 6.688 | 0.000 |
| 6 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| 7 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 22.579 | 22.579 | 0.000 |
| 8 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 15.706 | 15.706 | 0.000 |
| 9 | 0.009 | 0.000 | -0.009 | 0.000 | 0.000 | 9.158 | 9.149 | 0.009 |
| 10 | 0.009 | 0.000 | -0.009 | 0.000 | 0.000 | 0.000 | -0.009 | 0.000 |
| 11 | 170.886 | 419.862 | 248.977 | 170.886 | 419.862 | 498.560 | 327.674 | 170.886 |
| 12 | 122.625 | 184.904 | 62.279 | 122.625 | 184.904 | 585.439 | 462.814 | 122.625 |
| 13 | 5.335 | 5.695 | 0.360 | 5.186 | 5.695 | 5.695 | 0.360 | 5.186 |
| 14 | 3.322 | 3.621 | 0.299 | 3.322 | 3.621 | 3.621 | 0.299 | 3.322 |
| 15 | 0.791 | 0.791 | 0.000 | 0.791 | 0.791 | 0.791 | 0.000 | 0.791 |
| 16 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| 17 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| **Total** | **350.271** | **762.082** | **411.812** | **350.104** | **762.082** | **1327.069** | **976.799** | **350.112** |

Bracket's residue is almost entirely shared around the notch on the first three levels. Its 12.806 mm² of kernel-only residue exceeds the 0.035 mm² of patched-only residue. The whole-sample kernel totals are 46.195, 954.448 and 350.271 mm².

## Connected regions and cutoff accounting

The physical cutoff is strictly **greater than 5 mm²**. The second cutoff is strictly **greater than 0.25 R²**, which is **9 mm²** with the sample cutter. A row for a patched component carries its full area and the kernel cells inside the footprint. A kernel-only row covers a disjoint connected component of the kernel mask outside the patched mask. The `kernel_leaves_residue` field records any shared cell on a patched component, and the area shows how much. Both cutoffs apply to the area of the component being cataloged. Counts are split into patched / kernel-only. The full per-level inventory includes region IDs, both cutoff flags, overlap, descriptors and localized pass metrics. [Region inventory](residue/regions.csv)

| Mode | Sample | Count >5 | Patched / kernel >5 mm² | Count >0.25 R² | Patched / kernel >0.25 R² mm² |
| --- | --- | ---: | ---: | ---: | ---: |
| Scheduled harmonic-trial | Bracket | 3 / 1 | 33.425 / 39.507 | 3 / 0 | 33.425 / 33.390 |
| Scheduled harmonic-trial | Manifold | 17 / 0 | 5637.823 / 951.838 | 17 / 0 | 5637.823 / 951.838 |
| Scheduled harmonic-trial | Mold | 14 / 0 | 1309.816 / 340.620 | 14 / 0 | 1309.816 / 340.620 |
| Plain default | Bracket | 3 / 1 | 33.425 / 39.507 | 3 / 0 | 33.425 / 33.390 |
| Plain default | Manifold | 42 / 2 | 1398.964 / 931.034 | 20 / 0 | 1254.727 / 847.274 |
| Plain default | Mold | 11 / 0 | 744.188 / 340.611 | 10 / 0 | 736.154 / 340.611 |
| Posted-model default | Bracket | 3 / 1 | 33.425 / 39.507 | 3 / 0 | 33.425 / 33.390 |
| Posted-model default | Manifold | 41 / 2 | 1456.207 / 933.838 | 20 / 0 | 1317.709 / 850.078 |
| Posted-model default | Mold | 11 / 0 | 744.188 / 340.611 | 10 / 0 | 736.154 / 340.611 |

## Per-class residue and kernel passes

The class tables use the component counts for each cutoff and the corresponding area pairs in patched / kernel order. Family is inferred from the original untagged kernel path. “Compound” means the evaluator kept the original pass unclassified, commonly a series of arcs and returns. The family percentages and engagement angles use the 5 mm² cutoff. Shape descriptions refer to the visible passes in the representative crop. P95 and max use length-weighted, positive lateral engagement from the independent kernel section replay within one cutter radius of component cells. Entry ramps and leads are excluded from these quantiles. A station can contribute to multiple neighbouring regions. The angles describe local planar cutting load. The posted receipt supplies the authoritative production metrics above.

### Scheduled harmonic-trial

| Class | Count >5 | Patched / kernel mm² >5 | Count >0.25 R² | Patched / kernel mm² >0.25 R² | Kernel pass shape or family | P95 / max ° | Crop |
| --- | ---: | ---: | ---: | ---: | --- | ---: | --- |
| Bridge between lobes | 5 | 5182.664 / 842.625 | 5 | 5182.664 / 842.625 | Progressive overlapping loop and return arcs in each lobe, with some spiral and straight passes. The arcs stop short of a continuous bridge sweep. Compound 87%, one-way offset 11%, spiral 2% | 39.5 / 51 | [PNG](residue/bridge-between-lobes.png) |
| Funnel to a neck | 3 | 1050.196 / 265.878 | 3 | 1050.196 / 265.878 | Curved peel and one-way return passes from both wide approaches. The arcs narrow toward the island-to-wall throat and leave the middle. Compound 71%, one-way offset 29% | 45 / 50 | [PNG](residue/funnel-to-a-neck.png) |
| Thin skin | 27 | 748.204 / 223.462 | 26 | 748.204 / 217.345 | Straight wall-following runs with curved returns, plus spirals in pocket examples. The exterior example shows the kernel running along a side the patched path leaves. Compound 50%, one-way offset 42%, spiral 8% | 43.5 / 49.5 | [PNG](residue/thin-skin.png) |

Zero qualifying components for corner, strip along a wall, boss-top band, slot end, lobe tip, other.

### Plain default

| Class | Count >5 | Patched / kernel mm² >5 | Count >0.25 R² | Patched / kernel mm² >0.25 R² | Kernel pass shape or family | P95 / max ° | Crop |
| --- | ---: | ---: | ---: | ---: | --- | ---: | --- |
| Funnel to a neck | 8 | 956.391 / 638.886 | 8 | 956.391 / 638.886 | Curved peel and one-way return passes from both wide approaches. The arcs narrow toward the island-to-wall throat and leave the middle. Compound 51%, one-way offset 49% | 45.5 / 50 | [PNG](residue/funnel-to-a-neck.png) |
| Thin skin | 45 | 496.608 / 289.187 | 19 | 344.338 / 199.310 | Straight wall-following runs with curved returns, plus spirals in pocket examples. The exterior example shows the kernel running along a side the patched path leaves. Compound 62%, one-way offset 38% | 43.5 / 49.5 | [PNG](residue/thin-skin.png) |
| Corner | 5 | 508.992 / 379.151 | 5 | 508.992 / 379.151 | Nested returns from the two lobes approach the boss cap and the straight wall. The middle of the opposing scallops persists. Compound 60%, one-way offset 40% | 45 / 50 | [PNG](residue/corner.png) |
| Strip along a wall | 1 | 214.585 / 3.929 | 1 | 214.585 / 3.929 | A long near-wall stroke with curved end approaches follows the straight span. Small scallops persist near the end lobes. Compound 76%, one-way offset 24% | 44.5 / 48.5 | [PNG](residue/strip-along-a-wall.png) |

Zero qualifying components for bridge between lobes, boss-top band, slot end, lobe tip, other.

### Posted-model default

| Class | Count >5 | Patched / kernel mm² >5 | Count >0.25 R² | Patched / kernel mm² >0.25 R² | Kernel pass shape or family | P95 / max ° | Crop |
| --- | ---: | ---: | ---: | ---: | --- | ---: | --- |
| Funnel to a neck | 8 | 969.724 / 641.689 | 8 | 969.724 / 641.689 | compound 51%, one-way offset 49% | 45.5 / 50 | [PNG](residue/funnel-to-a-neck.png) |
| Thin skin | 44 | 490.869 / 289.187 | 19 | 344.338 / 199.310 | compound 64%, one-way offset 36% | 43.5 / 49.5 | [PNG](residue/thin-skin.png) |
| Corner | 5 | 508.992 / 379.151 | 5 | 508.992 / 379.151 | compound 60%, one-way offset 40% | 45 / 50 | [PNG](residue/corner.png) |
| Strip along a wall | 1 | 264.234 / 3.929 | 1 | 264.234 / 3.929 | compound 73%, one-way offset 27% | 44.5 / 48.5 | [PNG](residue/strip-along-a-wall.png) |

Zero qualifying components for bridge between lobes, boss-top band, slot end, lobe tip, other.

The bridge, funnel and skin classes cover **6,981.064 mm²**, or 99.7% of all scheduled patched residue. Their three crops use the scheduled paths. The corner and wall-strip crops use plain-default paths. Each crop includes both scored cutting paths, the two residue masks and a cutter circle.

## Geometry classifier

The diagnostic exports the evaluator's R/64 residue spans and scored strokes without another stock subtraction. Both masks share the stock-attached evaluator lattice. Coordinates exported for classification are in cutter radii. Components use eight neighbours. The stock seam establishes the frame and is carried through the transforms. A different serialized seam can change raster phase. World axes, sample labels and level labels play no role in the classifier.

For each footprint, the script measures its principal aspect ratio, five equal-length area-per-length widths, local width from the Euclidean distance to the footprint boundary, and convex hull fill. Erosion to 62% of the peak boundary distance detects a saddle if there are two substantial cores separated by at least R. The minimum peak distance is 0.5 R and each core must exceed 0.12 R². The nearest protected wall or open edge contributes adjacency within 0.24 R. Positive keep islands give boss adjacency and nearby wall directions give the side balance, end cap and directional spread. The boss-band label describes proximity to an island in the section plane.

The ordered rules start with a thin skin at local p90 width at or below 0.25 R, then test a narrow boss-adjacent band, separated lobe cores, facing walls with an end cap, and an elongated tapered shape with low hull fill and a nearby wall. They then test the long wall strip, the small region with changing wall direction, a compact or tapered lobe tip, and the fallback. A thin strand can join a broader patch, so the class is assigned to the entire connected footprint. [Classifier and plotter](map_residue.py)

## New coupons

Source dimensions come from actual section boundaries. Linear dimensions are in cutter radii `R`, with base R = 6 mm. Stock extents, entry placement and the features omitted during isolation are fixture design choices. All fixture dimensions are in `coupons.rs`.

| Coupon | Source region | Measured dimensions used | Synthetic section |
| --- | --- | --- | --- |
| **o-boss-bridge** | Scheduled Manifold L7 r1 | Cavity 9.220 R × 6.553 R, corner radius 0.445 R, boss radius 1.390 R and each wall gap 1.887 R | Rounded pocket, centered boss and opposed lobe entry seeds. |
| **p-island-funnel** | Scheduled Mold L11 r1 | Island radius 2.561 R, island-to-wall neck 2.050 R, straight wall length 13.333 R | Open circular island beside a straight wall, with access from both ends. |
| **q-exterior-thin-skin** | Scheduled Manifold L0 r1 | 0.276 R radial allowance, 16.667 R and 10.333 R straight runs, 0.057 R corner radius | L-shaped exterior skin with two perpendicular stock-to-wall allowances. |
| **r-boss-wall-corner** | Plain default Manifold L2 r1 | Boss cap radius 1.390 R, gap to wall 1.887 R, lobe half-span 4.610 R and corner radius 0.445 R | One lobe approaching the boss-to-wall return, with the far side capped to make the end blind. |

### Default and wavefront baselines

All **40** plans and tagged replays completed across the two modes and five variants. The base, 37° rotation, shift (0.37, −1.13) mm, mirror, and 2× entries below use independent coupon reachable residue in mm². The 2× area is divided by four in the main columns, followed by its physical area in parentheses. Every wavefront variant recorded at least one solve. The synthetic inputs contain section geometry and entry seeds. The production STEP replay harness has no kernel equivalent for these sections. [Exact coupon gates, orderliness, loads and twin comparisons](residue/coupon-replay.json)

| Coupon | Fronts | Base | Rotate | Shift | Mirror | 2× normalized (actual) | Failed gates in variant order |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| o-boss-bridge | default | 917.895 | 919.494 | 917.895 | 927.923 | 931.456 (3725.824) | VTR / ECVTR / VTR / DVTR / CVTR |
| o-boss-bridge | wavefront | 1521.369 | 1521.369 | 1521.369 | 1521.369 | 1521.369 (6085.477) | R / R / R / R / R |
| p-island-funnel | default | 3664.468 | 3687.592 | 3664.468 | 3688.137 | 3664.468 (14657.871) | ETR / CTR / ETR / CTR / ECTR |
| p-island-funnel | wavefront | 724.825 | 724.825 | 724.825 | 715.096 | 724.825 (2899.301) | XTR / XTR / XTR / XR / XTR |
| q-exterior-thin-skin | default | 278.446 | 278.446 | 278.446 | 278.446 | 278.446 (1113.785) | R / R / R / R / R |
| q-exterior-thin-skin | wavefront | 185.713 | 185.713 | 185.713 | 222.170 | 185.713 (742.852) | R / R / R / R / R |
| r-boss-wall-corner | default | 550.406 | 550.485 | 550.406 | 550.898 | 550.406 (2201.625) | TR / CVTR / TR / TR / CTR |
| r-boss-wall-corner | wavefront | 484.928 | 484.928 | 484.928 | 486.888 | 484.928 (1939.711) | R / R / R / R / R |

E is engagement, D is climb direction, C is at-depth clearance, X is same-family crossings, V is reversals, T is unexcepted tiny moves and R is the reachable-residue limit. G checks legal centres and protected overlap and passed in all variants. The posted schedule and visual gates are outside this synthetic replay. The wavefront bridge retained 1,521.369 of 1,912.746 mm² on every variant. Wavefront lowers base residue on the other three coupons. Its funnel still has same-family crossings and all four coupons fail the residue gate.

## Verification and reproduction

All 111 level exports across the three plan modes close their patched, kernel and shared cell-area accounts against the section evaluator. Separate fixed-path replays on Bracket L0, Manifold L7 and Mold L11 held the paths fixed under each of the four similarities. All 12 comparisons preserved the cutter-cutoff classifications, normalized areas, descriptors and local kernel p95/max. The physical cutoff still measures mm² when the cutter is doubled. The focused evaluator suite passed 24 tests with one existing fixture-dependent test skipped. The production replay used the release `s5_after_camcheck` test binary built from the same production source and sample inputs as this checkout. Full replay logs are under `/private/tmp/s5-run19a/replay`.

The executable added-line scan outside `coupons.rs` found zero hits for the fixture literals `114`, `84`, `104`, `74`, `8.4` and `16.8`. It also found zero fixed level or depth conditions and zero fixture coordinate tuples. The two numeric pair candidates are the connectivity stencil shape and the empty point-array shape. The report and CSV contain measured level labels and coordinates. `git diff --check` passed.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
export OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=1
spike=cam/spikes/s5-front
design=cam/design/multiaxis/s5/iter4
receipts=$(mktemp -d /private/tmp/s5-run19a.XXXXXX)

nix develop --offline -c cargo build --release --offline -j 6 --manifest-path "$spike/Cargo.toml"
s5="$spike/target/release/s5"
for sample in bracket manifold mold; do
  input="target/s5/$sample"
  scheduled="$receipts/scheduled/$sample"
  S5_POST_MODEL="$design/run15d/$sample/after-camcheck.json" \
    nix develop --offline -c "$s5" plan "$input" "$scheduled" --fronts harmonic-trial
  S5_SAMPLE="$sample" S5_AFTER_DIR="$scheduled" S5_AFTER_CAMCHECK="$scheduled/after-camcheck.json" \
    nix develop --offline -c cargo test --release --offline -j 6 -p chipwise-cam --lib \
    s5_after_camcheck -- --ignored --test-threads=1
  nix develop --offline -c "$s5" compare "$input" "$scheduled" --residue-data

  plain="$receipts/plain-default/$sample"
  nix develop --offline -c "$s5" plan "$input" "$plain"
  nix develop --offline -c "$s5" compare "$input" "$plain" --residue-data
done

# Use Python with NumPy, SciPy, Shapely and Matplotlib.
python "$design/run19-mac/map_residue.py" "$receipts/scheduled" \
  "$receipts/scheduled.json" --pictures "$receipts/scheduled-crops"

nix develop --offline -c "$s5" coupons generate "$receipts/generated"
for fronts in default wavefront; do
  nix develop --offline -c python "$spike/run16.py" coupon-twins \
    --coupon-dir "$receipts/generated" --fronts "$fronts" --out "$receipts/$fronts" \
    --coupon o-boss-bridge --coupon p-island-funnel \
    --coupon q-exterior-thin-skin --coupon r-boss-wall-corner
done
```

To reproduce posted-model default, supply the same `S5_POST_MODEL` to `s5 plan` with the front flag omitted and replay that directory. The Manifold receipt is written before the omitted-cut assertion trips.
