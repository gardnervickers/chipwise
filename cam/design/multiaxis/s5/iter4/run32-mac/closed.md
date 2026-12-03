# Run 32 · Inline departure and approach trials

## Planner integration

The experiment is available with `S5_INLINE_DEPARTURES=1`. The default remains the verified Run 31 travel rule. The final binary reproduces all seven Bracket paths, tags and inline receipt geometries from the enabled trial when the flag is set, and all seven Run 31 paths and tags with the flag unset. [Flag parity hashes](/private/tmp/s5-run32/opt-in-parity.json)

The inline hook runs in `Planner::commit_as` after the planner has selected a pass and its provisional approach. It uses the existing world-chart replay to synchronize all emitted cuts before testing a new same-floor connection. A removal-free Run 31 connection takes precedence. The retrace candidate also checks the existing direct strip, exterior and exact-retrace cases before proposing a cutting curve.

The proposal uses the existing tangent arc geometry with radii R/2 and R. It requires protected-stock and centre legality, the normal section chord check and the chronological committed-stock load check. The section gate must succeed first. The loaded chord is immediately stamped into the trial's scheduled column stock, its section replay and its travel mask. A successful proposal must reach the chosen pass, cost less than the direct lift, show cutting engagement in the committed stock check, and preserve a section certificate for the next pass body. Rejected proposals leave the selected pass and committed stock unchanged.

The retrace variant may reverse exact chords of the same original pass for at most R before trying another release point. The exact reverse must have a full-height prior sweep and true-radius section clearance. The linker separately verifies each planned nominal retrace before preserving it, and performs an explicit section replay on inline cuts. A failed inline section check cannot enter the ordinary committed-stock fallback or the deferred recovery loop. The ordinary cut fallback still uses its previous code path.

The committed connection is emitted before the body as separate cut tags and a cleared floor link. These tags delimit independent job scheduling. The rebuilt body material includes the new cuts. The distance field, cut-chord history, live-area counter and Poisson grid reflect the added sweep before the next pass is selected. Roll-off and approach area are newly removed R/64 section cells from the chronological travel mask. Zero area in that column means zero cell centres changed. The fixed-axis stock probes can register contact at smaller scales.

### Files and hooks

- `wavefront/inline_departure.rs` holds the shared inline rule and receipts.
- `plan/mod.rs` records the receipts and calls the inline rule in `Planner::commit_as`.
- `wavefront/mod.rs` registers the module and updates the live-area counter and Poisson grid over the added sweep.
- `wavefront/arrival.rs` exposes synchronized scheduled stock and section replay to the rule.
- `wavefront/departure.rs` shares the existing arc geometry. The motion-stage departure still adds removal-free travel.
- `eval/travel_stock.rs` measures remaining section-mask area for the receipt.
- `plan/motion.rs` preserves proven planned retraces and omits the fallback for inline cut chords alone.

The existing d/o posted-stock transfer test passes on all 16 variants. The standard coupon gate reports 40/40 motion passes, 35/40 prior coverage passes and unchanged paths, tags and reachable residue in every variant. The standard coupon calls supply no chronological posted stock, so the inline hook cannot accept a cut there. The frozen sample runs started after the coupon gates. [Coupon receipt](/private/tmp/s5-run32/candidate-v5/coupons-complete.json) · [d/o transfer test](/private/tmp/s5-run32/transfer-test-v5.log)

## Result

The enabled trial preserves the exact independent wrong-side and above-normal verdicts and reachable residue on all 37 levels. All six posted motion checks are zero. Manifold's posted non-cutting time drops by 7.354 s from Run 31 to 883.948 s. This leaves 39.107 s above the 844.841 s kernel. The posted time assertion accounts for its exit 101. Bracket and Mold exit 0. The experiment remains opt-in.

The first trial used the immediate source pose and recovered six exact scoped Manifold lifts with inline cuts. Its posted Manifold time was 888.127 s. An intermediate retrace trial exposed an extra lift when chart reprojection moved an endpoint off the exact prior chord. The final trial preserves the original stored local vertex through chart export. Its planned retraces survived as exact floor reversals. [First trial](/private/tmp/s5-run32/design/candidate-report.md) · [Final trial receipts](/private/tmp/s5-run32/candidate-v5)

The historical Manifold groups overlap on 53 pairs, giving 141 unique Run 31 lifts. Those links account for 86.514 posted seconds in the Run 31 receipts. The corresponding Run 30 links account for 42.399 seconds. Recovering the old links at those prices would save 44.115 s against the required 46.461 s. The matched tag totals describe the old link costs. They leave open the cost of a different route or pass schedule. Some unresolved pairs are internal contour-air gaps in a single trial. The inline cutting hook applies at the boundary between committed trials. [Scope and link timing audit](/private/tmp/s5-run32/design/notes.md)

## Whole-schedule gates

Build order is e0541658 → Run 31 → Run 32. Lifts are committed linker records. The posted safety vector is engaged link, wrong direction, rapid collisions, entry violations, omitted cut chords and omitted entry chords. Plan time sums reported level wall timers. The cached production camcheck SHA-256 was `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`.

| Sample | Scheduled lifts | Posted non-cutting s | Kernel s | Reachable residue mm² | Plan s | Six posted checks | Camcheck exit |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 138 → 132 → 127 | 141.264 → 139.840 → 137.339 | 622.617 | 26.314 → 26.314 → 26.314 | 38.450 → 35.841 → 37.935 | 0/0/0/0/0/0 → 0/0/0/0/0/0 → 0/0/0/0/0/0 | 0 → 0 → 0 |
| Mold | 385 → 340 → 326 | 260.159 → 255.232 → 251.946 | 542.651 | 781.102 → 781.102 → 781.102 | 48.614 → 44.989 → 74.609 | 0/0/0/0/0/0 → 0/0/0/0/0/0 → 0/0/0/0/0/0 | 0 → 0 → 0 |
| Manifold | 1723 → 1252 → 1235 | 986.873 → 891.302 → 883.948 | 844.841 | 1,031.616 → 1,031.616 → 1,031.616 | 210.746 → 200.936 → 219.581 | 0/0/0/0/0/0 → 0/0/0/0/0/0 → 0/0/0/0/0/0 | 101 → 101 → 101 |

### Independent acceptance by level

| Sample | Wrong-side mm | Over-normal unrecorded mm | Exact angular levels | Residue ≤ e0541658 levels |
| --- | --- | --- | --- | --- |
| Bracket | 0.000000000 → 0.000000000 → 0.000000000 | 0.072682341 → 0.072682341 → 0.072682341 | 7/7 | 7/7 |
| Mold | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 | 18/18 | 18/18 |
| Manifold | 0.000000000 → 0.000000000 → 0.000000000 | 0.339329420 → 0.339329420 → 0.339329420 | 12/12 | 12/12 |

#### Bracket

| Level | Kernel residue mm² | Reachable residue mm² | Scheduled lifts | Plan s | Wrong-side mm | Over-normal unrecorded mm |
| --- | --- | --- | --- | --- | --- | --- |
| 0 | 17.262 | 8.771 → 8.771 → 8.771 | 37 → 37 → 36 | 13.508 → 13.236 → 13.615 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 1 | 14.959 | 8.771 → 8.771 → 8.771 | 36 → 36 → 35 | 6.673 → 5.932 → 6.330 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 2 | 13.975 | 8.771 → 8.771 → 8.771 | 25 → 24 → 24 | 2.412 → 2.192 → 2.955 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 3 | 0.000 | 0.000 → 0.000 → 0.000 | 14 → 13 → 12 | 1.006 → 0.897 → 0.929 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 4 | 0.000 | 0.000 → 0.000 → 0.000 | 13 → 11 → 10 | 1.025 → 0.898 → 0.924 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 5 | 0.000 | 0.000 → 0.000 → 0.000 | 12 → 10 → 9 | 13.663 → 12.539 → 13.035 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 6 | 0.000 | 0.000 → 0.000 → 0.000 | 1 → 1 → 1 | 0.164 → 0.145 → 0.147 | 0.000000000 → 0.000000000 → 0.000000000 | 0.072682341 → 0.072682341 → 0.072682341 |

#### Mold

| Level | Kernel residue mm² | Reachable residue mm² | Scheduled lifts | Plan s | Wrong-side mm | Over-normal unrecorded mm |
| --- | --- | --- | --- | --- | --- | --- |
| 0 | 0.000 | 10.195 → 10.195 → 10.195 | 7 → 7 → 7 | 0.093 → 0.097 → 0.130 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 1 | 0.000 | 9.088 → 9.088 → 9.088 | 11 → 11 → 11 | 0.133 → 0.156 → 0.212 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 2 | 0.000 | 0.000 → 0.000 → 0.000 | 1 → 1 → 1 | 0.038 → 0.038 → 0.038 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 3 | 47.294 | 100.037 → 100.037 → 100.037 | 62 → 53 → 53 | 7.671 → 7.691 → 9.017 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 4 | 0.000 | 66.823 → 66.823 → 66.823 | 5 → 5 → 5 | 0.056 → 0.078 → 0.152 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 5 | 0.000 | 13.482 → 13.482 → 13.482 | 6 → 4 → 4 | 0.051 → 0.053 → 0.072 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 6 | 0.000 | 0.000 → 0.000 → 0.000 | 36 → 36 → 36 | 8.987 → 8.229 → 10.460 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 7 | 0.000 | 12.639 → 12.639 → 12.639 | 1 → 1 → 1 | 0.024 → 0.022 → 0.022 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 8 | 0.000 | 0.000 → 0.000 → 0.000 | 1 → 1 → 1 | 0.040 → 0.035 → 0.035 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 9 | 0.009 | 0.000 → 0.000 → 0.000 | 1 → 1 → 1 | 0.024 → 0.021 → 0.021 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 10 | 0.009 | 2.707 → 2.707 → 2.707 | 1 → 1 → 1 | 0.017 → 0.015 → 0.015 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 11 | 170.886 | 344.962 → 344.962 → 344.962 | 124 → 103 → 98 | 19.163 → 17.237 → 27.509 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 12 | 122.625 | 209.153 → 209.153 → 209.153 | 107 → 101 → 92 | 11.716 → 10.771 → 25.227 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 13 | 5.335 | 7.436 → 7.436 → 7.436 | 5 → 5 → 5 | 0.147 → 0.135 → 0.526 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 14 | 3.322 | 3.788 → 3.788 → 3.788 | 4 → 4 → 4 | 0.042 → 0.038 → 0.427 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 15 | 0.791 | 0.791 → 0.791 → 0.791 | 4 → 4 → 4 | 0.026 → 0.023 → 0.372 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 16 | 0.000 | 0.000 → 0.000 → 0.000 | 0 → 0 → 0 | 0.009 → 0.008 → 0.008 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 17 | 0.000 | 0.000 → 0.000 → 0.000 | 9 → 2 → 2 | 0.377 → 0.342 → 0.367 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |

#### Manifold

| Level | Kernel residue mm² | Reachable residue mm² | Scheduled lifts | Plan s | Wrong-side mm | Over-normal unrecorded mm |
| --- | --- | --- | --- | --- | --- | --- |
| 0 | 40.289 | 47.039 → 47.039 → 47.039 | 129 → 112 → 112 | 4.143 → 4.304 → 4.807 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 1 | 2.549 | 0.000 → 0.000 → 0.000 | 115 → 96 → 95 | 3.734 → 3.828 → 4.397 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 2 | 184.535 | 224.578 → 224.578 → 224.578 | 288 → 237 → 235 | 46.970 → 42.159 → 44.546 | 0.000000000 → 0.000000000 → 0.000000000 | 0.158492676 → 0.158492676 → 0.158492676 |
| 3 | 190.696 | 231.750 → 231.750 → 231.750 | 280 → 209 → 205 | 49.127 → 44.931 → 47.593 | 0.000000000 → 0.000000000 → 0.000000000 | 0.180836744 → 0.180836744 → 0.180836744 |
| 4 | 22.931 | 26.367 → 26.367 → 26.367 | 9 → 8 → 8 | 0.073 → 0.072 → 0.116 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 5 | 154.793 | 169.541 → 169.541 → 169.541 | 288 → 202 → 198 | 34.176 → 33.819 → 36.914 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 6 | 188.288 | 168.390 → 168.390 → 168.390 | 282 → 184 → 180 | 34.801 → 34.332 → 37.941 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 7 | 170.367 | 163.775 → 163.775 → 163.775 | 289 → 190 → 188 | 37.163 → 36.950 → 42.565 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 8 | 0.000 | 0.044 → 0.044 → 0.044 | 10 → 4 → 4 | 0.119 → 0.117 → 0.162 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 9 | 0.000 | 0.044 → 0.044 → 0.044 | 11 → 4 → 4 | 0.147 → 0.142 → 0.190 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 10 | 0.000 | 0.044 → 0.044 → 0.044 | 11 → 3 → 3 | 0.144 → 0.141 → 0.179 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |
| 11 | 0.000 | 0.044 → 0.044 → 0.044 | 11 → 3 → 3 | 0.149 → 0.141 → 0.173 | 0.000000000 → 0.000000000 → 0.000000000 | 0.000000000 → 0.000000000 → 0.000000000 |

### Inline phases and scoped lift replacement

A planned inline receipt is counted when its commit records the transfer. An emitted receipt requires a unique matching floor span with the expected directed cut arcs and an unbroken floor route. Removed areas use the planner’s section raster. Matching to the historical lift scope uses the directed floor endpoint pair, with roll and approach overlap counted once. A changed cut family or heading can leave an old pair unmatched.

| Sample | Inline planned / emitted | Roll count / mm / mm² | Approach count / mm / mm² | Inline retrace count / mm | Unique scope | Inline replacement | Other stay-down | Still lifts | Unmatched / ambiguous |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 7 / 7 | 7 / 23.494715 / 9.791016 | 3 / 3.915786 / 0.000000 | 1 / 0.218035 | 18 | 6 | 0 | 10 | 2 / 0 |
| Mold | 11 / 11 | 11 / 16.446300 / 0.000000 | 11 / 15.663143 / 0.000000 | 1 / 1.873887 | 93 | 9 | 2 | 80 | 2 / 0 |
| Manifold | 12 / 12 | 11 / 17.229457 / 1.125000 | 11 / 16.446300 / 0.000000 | 8 / 1.050966 | 141 | 12 | 4 | 125 | 0 / 0 |

An additional classification checks every emitted inline receipt against the Run 31 path. Prior stay-down means the same floor endpoints already connected without a rise in Run 31. A missing endpoint, altered order, or conflicting match remains unmatched or ambiguous.

| Sample | Emitted inline from scoped lift | Emitted inline from other prior lift | Emitted inline from prior stay-down | Emitted inline unmatched or ambiguous |
| --- | --- | --- | --- | --- |
| Bracket | 6 | 0 | 0 | 1 |
| Mold | 9 | 1 | 0 | 1 |
| Manifold | 12 | 0 | 0 | 0 |

### Fed air by phase

The independent evaluator flags a fed run when more than half of its length has engagement below 5°. The rows attribute those flagged chord spans in millimetres and as percentages of the complete fed length. The ordinary cut or entry category reconciles the table to the evaluator total.

| Sample | Build | Retrace | Ordinary Roll-Off | Ordinary Approach | Inline Roll-Off | Inline Approach | Inline Retrace | Ordinary Link | Ordinary Cut Or Entry | Total flagged | Fed length mm |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | e0541658 | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 51.235 (0.343%) | 1,344.216 (9.005%) | 1,395.451 (9.349%) | 14,926.723 |
| Bracket | Run 31 | 0.218 (0.001%) | 7.048 (0.047%) | 6.265 (0.042%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 45.743 (0.306%) | 1,346.335 (9.011%) | 1,405.609 (9.408%) | 14,941.028 |
| Bracket | Run 32 | 1.566 (0.010%) | 6.265 (0.042%) | 6.265 (0.042%) | 3.916 (0.026%) | 2.349 (0.016%) | 0.218 (0.001%) | 62.672 (0.418%) | 1,350.315 (9.008%) | 1,433.567 (9.563%) | 14,990.513 |
| Mold | e0541658 | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 35.511 (0.131%) | 8,971.753 (33.207%) | 9,007.264 (33.339%) | 27,017.365 |
| Mold | Run 31 | 8.010 (0.029%) | 10.181 (0.037%) | 5.482 (0.020%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 276.381 (1.011%) | 8,990.258 (32.881%) | 9,290.311 (33.978%) | 27,342.050 |
| Mold | Run 32 | 9.576 (0.035%) | 10.181 (0.037%) | 8.615 (0.031%) | 3.916 (0.014%) | 3.916 (0.014%) | 1.874 (0.007%) | 547.865 (1.981%) | 9,004.322 (32.561%) | 9,590.264 (34.680%) | 27,653.404 |
| Manifold | e0541658 | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 38.214 (0.183%) | 5,076.014 (24.344%) | 5,114.228 (24.527%) | 20,851.097 |
| Manifold | Run 31 | 612.644 (2.619%) | 399.410 (1.707%) | 296.033 (1.265%) | 0.000 (0.000%) | 0.000 (0.000%) | 0.000 (0.000%) | 1,101.580 (4.709%) | 5,203.590 (22.242%) | 7,613.258 (32.542%) | 23,394.857 |
| Manifold | Run 32 | 613.180 (2.607%) | 405.675 (1.725%) | 303.865 (1.292%) | 10.181 (0.043%) | 14.097 (0.060%) | 1.051 (0.004%) | 1,176.724 (5.003%) | 5,203.590 (22.125%) | 7,728.363 (32.860%) | 23,519.060 |

[Raw transfer and replay audit](/private/tmp/s5-run32/design/audit32-v5.json)

## Run 31 ordinary-cut fallback

I checked the retained Run 31 schedules and the independent rebuild of the same commit. All 37 emitted paths matched, as did the ordinary fallback counters and independent angular totals. The `restored_on_committed_stock` counter increments only when the ordinary cut failed its section sweep and passed `committed_climb`. Its value is zero on every measured level. The chord filter is therefore empty, and the witness TSV contains only its header. [Run 31 independent verification](/private/tmp/s5-verify31-out/verification.md) · [Per-level counters and artifact hashes](/private/tmp/s5-run32/fallback/levels.tsv) · [Witness ledger](/private/tmp/s5-run32/fallback/witnesses.tsv)

| Sample | Levels | Accepted after section refusal | Accepted length mm | Above normal on those chords mm | Wrong direction on those chords mm |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 7 | 0 | 0.000000 | 0.000000 | 0.000000 |
| Mold | 18 | 0 | 0.000000 | 0.000000 | 0.000000 |
| Manifold | 12 | 0 | 0.000000 | 0.000000 | 0.000000 |

Whole-schedule independent above-normal lengths were 0.072682340720 mm on Bracket, 0.000000000000 mm on Mold and 0.339329420329 mm on Manifold. The independent wrong-direction length was zero on all three.

## Source checks

The literal grep found no sample identities, fixture dimensions, numbered level predicates or patch coordinates in the changed planner source. The production source diff is empty and split remains disabled. [Literal grep](/private/tmp/s5-run32/literal-grep.log)
