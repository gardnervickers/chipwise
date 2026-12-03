## Field trials and refusals

The grid is solved once for each attempted region. The coarse pitch stays at R/8. At narrow wall gaps the refinement preserves the vector corridor and relaxes its low-complement nodes for 64 ordered sweeps. The search keeps (1-u) in floating point and brackets small complements in log space. Contours are cached by scalar value and each region has a 100-trial budget. The planner tries tangent departures from the actual completed chord and rejects candidate run-ups that cross committed centre cuts. The exact wall pass and independent chord verification still determine which geometry can be kept.

| Level or region | Run 12 → run 13a last accepted trial u | Run 13a terminal or continuation refusal |
| --- | --- | --- |
| Mold L11 exterior | 0.842112 → 0.916247 | At u = 0.942254 an arrival chord ended at (50.615, −1.046) after crossing a committed cut outside the inflated clearance. A smaller trial at u = 0.917872 stopped at (51.872, 86.536). At u = 0.968262 the check measured 50.5° at (49.463, 7.918) against 50.1303°. |
| Mold L12 exterior | 0.840936 → 0.998094 | The terminal vector chord from (50.64447, 2.00016) to (50.64447, 33.25531) crosses old chords 18177 and 18179 at Y = 2.37954 and 3.21267 mm in the trial. The rise to u = 0.999047 also exceeded the normal limit near (46.607, 58.496). |
| Manifold L5 left lobe | 0.855017 → 0.981608 | The u = 0.989608 trial crossed a committed cut and ended its rejected chord at (27.650, 35.701). The sample at (25.898, 41.367) reached 50.5° against 50.1303° at u = 0.985608. The u = 0.981858 front had no clear tangent start near (31.561, 26.801). |
| Manifold L5 right lobe | 0.908201 → 0.978656 | At u = 0.986656 a crossing blocked an arrival ending at (56.345, 38.120). The u = 0.982656 trial reached 50.5° at (58.390, 32.909). The u = 0.979156 front had no clear tangent start near (58.338, 33.419). |

The run 11 L11 crossing documented in the run 12 report at u = 0.431665 intersected chord 9331 at (53.2953, −5.1111), where consecutive raw contours were only 0.05630 mm apart. The attempted roll chord was 0.36244 mm long. Run 13a moved through that phase range, then met the later arrivals in the table. An intermediate experiment advanced to u ≈ 0.985 with 213 trial passes and still failed the wall. It left a 525.76 mm² planner-grid patch near (49.359, 42.047). The final candidate retains the fallback on both Mold levels. The L12 subdivision probe also rejected the exact wall. The last trial rejected a subdivided segment ending at (50.64449, 67.17974), so the long initial chord did not explain all the crossings.

The L11 neck is 0.299502 mm wide at (50.519780, 42.075439). Its centre complement is 8.19456 × 10⁻²¹ on the 200 × 160 grid. The discrete saddle at (50.519780, 42.177194) has complement 5.49012 × 10⁻²¹. Marching squares traces one surrounding contour just below the saddle and two above it. The cutting trial stops before either branch can be machined. L12 has one joined exterior boss ring in the dumped centre domain.

The Manifold L5 terminal tip search reached the 57.0° bin against the 56.9662° finishing ceiling at all four tips. The final samples were (33.405, 49.034), (32.972, 23.694), (51.924, 50.224), and (51.261, 25.245). The kernel witnesses 4224 and 8066 lie in separate legal lobes. The 8.701–8.708 mm centre gap still leaves 3.292–3.299 mm of overlap between the tip discs. The retained run 13a path reproduces none of the kernel's 43.585 mm² clearance in these two patches. A follow-up trial that kept only the certified prefix of each tip run-up also left 216.76 mm² and cleared none of either bridge patch. Both Manifold lobes roll back on L2–L3 and L5–L7. The retained path still records 512 spike reversals across Manifold. Its first posted wrong-direction sample remains on L1 at (34.58184, 44.38125, −6.8), between the destination points of source chords 381 and 382 in the wall-offset pass.

[Full Mold L11 trace](diagnostics/mold-l11.log.gz) · [Mold L12 trace](diagnostics/mold-l12.log.gz) · [Manifold L5 trace](diagnostics/manifold.log.gz)

## Work and coverage

Manifold L5 plan time fell from 4,674.77 ms to 2,362.28–2,571.06 ms. The first run's field/check times fell from 322.97/3,788.33 ms to 100.84/1,933.74 ms, while contour traces and chord checks rose from 694/405,103 to 723/414,588. Its two lobe trials used 46 distinct values in 58 trials and 59 values in 68 trials. Manifold L0 remains the largest regression at 5,815–7,208 ms, up from 4,102 ms. The start-to-wall attempts leave substantial work in the same fallback regions. The seed orbit has a 3 mm radius. At that radius a 148° heading change takes 7.75 mm, inside the evaluator’s 12 mm reversal window.

Mold L11 used 65 contour values in 72 trials, with 9,215 active nodes, 54 PCG iterations and 16,960 local stencil updates. L12 used 78 values in 93 trials. Whole-level chord checks rose from 135,304 to 253,738 on L11 and from 101,035 to 144,636. These checks and engagement replay dominate the operation time. The improved timings do not meet the 3 s Manifold or 5 s Mold operation budgets.

| Level | Reachable residue mm², kernel → run 12 → run 13a | Plan ms, kernel → run 12 → run 13a minimum |
| --- | --- | --- |
| Mold L11 | 170.89 → 419.48 → 419.48 | 988.08 → 4,811.08 → 3,499.76 |
| Mold L12 | 122.62 → 184.90 → 184.90 | 3,557.39 → 3,133.94 → 1,877.75 |
| Manifold L5 | 154.79 → 216.76 → 216.76 | 568.48 → 4,674.77 → 2,362.28 |

All 37 retained plans passed the spike chord verification. The highest recorded finishing share was 0.381%, on Manifold L11. The posted replay still measures stock contact on fed links in all three samples and wrong-direction stock contact on Manifold. The focused spike tests passed. The 37 paths, tags and deterministic counters match across three single-thread release repeats after excluding timing fields.

## Bracket L2 notch spacing

| Family | Passes | Predecessor spacing mean mm | Raw spacing CV | CV of spacing divided by equivalent radial width | Samples used for raw / normalized CV |
| --- | --- | --- | --- | --- | --- |
| Left notch peel | 6 | 0.267 | 0.694 | 0.576 | 73 / 35 |
| Right offset ring | 12 | 1.769 | 0.0013 | 0.359 | 2,742 / 2,305 |

The normalization divides each predecessor distance by the chord-mean (R(1-cos 	heta)), inferred from independent replay engagement, and uses chord means at or above the equivalent width for half aim. The notch convergence is visible in the path and remains after normalization. This run leaves the raw spacing gate in place. [Bracket L2 machinist view](bracket/machinist-level-2.png).

## Machinist views

All 37 views were inspected. Bracket L0–L2 show straight, evenly spaced right lanes and short peels converging at the left notch. L3–L6 show the shallow perimeter approaches and the narrow right-side band at L5. Manifold L0–L1 still show tight pocket turns and consecutive north-edge bands. On L2–L3 and L5–L7, the pocket passes bunch at the inner tips and stop short of sweeping the bridge patches. L4 shows the slot rails. The later exterior levels show one perimeter wrap.

Mold L0–L2, L4–L5, and L7–L10 show the shrinking pocket rings. L3 has left-side lanes, an exterior pass, and the separate slot. L6 has short parallel lanes across the round rest patch. L11 and L12 still show dense fallback bands squeezed between the bosses. L13 has a complete outside wall pass and a slot. L14 and L15 show the slot entries. L16 has an empty centre domain and zero kernel points, so its lateral p95 and timing gates are vacuous. L17 shows the terminal perimeter.

The newly retained wall passes are the single exterior wraps on Manifold [L2](manifold/machinist-level-2.png), [L3](manifold/machinist-level-3.png), and [L5](manifold/machinist-level-5.png). Other retained terminal wall passes appear in Manifold [L6](manifold/machinist-level-6.png), [L8](manifold/machinist-level-8.png), [L9](manifold/machinist-level-9.png), [L10](manifold/machinist-level-10.png), [L11](manifold/machinist-level-11.png), and Mold [L13](mold/machinist-level-13.png), [L17](mold/machinist-level-17.png).
