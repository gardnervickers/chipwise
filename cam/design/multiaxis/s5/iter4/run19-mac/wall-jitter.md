# S5 run 19 · construction twins (wall jitter, production dump build)

Every synthetic coupon now has three construction twins besides rotate/shift/mirror/2x, written by `s5 coupons twins` for any dump that names a corpus coupon (real sections already carry production tolerances and get none):

- `wall-plus` / `wall-minus`: the same coupon with the wall offset and centre-domain boundary at R + 1 µm and R − 1 µm (corpus base: R + 0.4 µm construction margin).
- `dump`: built as production dumps come out (tolerances read from the sampled dumps' `approximation` fields): part arcs tessellated at chord error 0.00140625 mm, offsets at 0.0009375 mm, wall at exactly R, every coordinate quantised to 0.00099609375 mm. Measured walls land at R − 0.00095 … R + 0.00051 mm, matching the samples (R ± 0.0009).

Base fixtures regenerate byte-identical. `run16.py coupon-twins` runs all eight variants (`COUPON_TWINS`).

Remaining reachable stock (mm², independent reach on the coupon section, single thread), commit-time planners:

| Coupon | default base | +1 µm | −1 µm | dump | wavefront base | +1 µm | −1 µm | dump |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| a-straight-band | 351.34 | 351.34 | 351.34 | 351.34 | 0.0 | 0.0 | 9.37 | 0.0 |
| b-convex-band | 1.2 | 1.2 | 1.16 | 1.01 | 0.0 | 0.0 | 79.92 | 71.03 |
| c-round-pocket | 16.06 | 15.45 | 16.87 | 15.06 | 144.07 | 148.61 | 144.14 | 163.07 |
| d-off-centre-rectangle | 44.23 | 44.6 | 48.52 | 44.23 | 1098.95 | 1098.95 | 1098.95 | 1098.95 |
| e-one-boss | 848.62 | 844.58 | 798.5 | 790.42 | 1555.66 | 1555.56 | 1555.73 | 1555.67 |
| f-two-bosses | 95.12 | 101.95 | 91.0 | 87.81 | 1095.22 | 1094.98 | 1095.43 | 1095.19 |
| g-narrow-channel | 30.9 | 30.79 | 31.16 | 30.9 | 56.39 | 56.36 | 56.53 | 56.39 |
| h-bottleneck | 856.53 | 837.98 | 952.86 | 838.99 | 1364.16 | 1364.02 | 1364.16 | 1364.16 |
| i-funnel | 188.25 | 190.67 | 190.2 | 204.01 | 1201.98 | 1201.84 | 1202.02 | 1201.98 |
| j-reserved-bore | 353.12 | 192.91 | 350.78 | 353.13 | 826.13 | 826.05 | 826.25 | 826.15 |
| k-one-pass-skin | 7.04 | 6.99 | 7.05 | 2.23 | 202.22 | 202.11 | 202.25 | 202.24 |
| l-asymmetric-skin | 2.43 | 2.35 | 2.33 | 2.45 | 0.0 | 0.0 | 65.73 | 65.88 |
| m-tool-diameter | 0.0 | 0.0 | 0.0 | 641.23 | 0.0 | 0.0 | 0.0 | 641.23 |
| n-short-side-band | 0.28 | 0.32 | 0.25 | 0.28 | 181.77 | 0.0 | 178.52 | 267.06 |
| o-boss-bridge | 917.89 | 917.6 | 914.41 | 925.22 | 1521.37 | 1521.26 | 1521.69 | 1521.35 |
| p-island-funnel | 3664.47 | 3664.44 | 3664.48 | 3664.27 | 724.83 | 726.28 | 680.73 | 756.55 |
| q-exterior-thin-skin | 278.45 | 278.45 | 278.45 | 278.45 | 185.71 | 185.74 | 185.4 | 0.01 |
| r-boss-wall-corner | 550.41 | 550.26 | 550.58 | 550.39 | 484.93 | 484.78 | 485.11 | 484.91 |

Readings:

- Wavefront is wall-tolerance sensitive: a, b, l and n clear (or nearly) with the wall outside R and leave stock at exactly R or inside it (a 0 → 9.4, b 0 → 79.9/71.0, l 0 → 65.7/65.9, n 0 at +1 µm → 181.8 at R, 178.5 at −1 µm, 267.1 dump). Coupon n at +1 µm clears completely, confirming the exact-wall certificate as the cause of the Bracket short-front residue.
- The default (patched) planner is mostly insensitive, except j-reserved-bore (353 → 193 at +1 µm) and e/h/f moving by 5–10 %.
- m-tool-diameter `dump`: both planners refuse the exact-fit slot entry ("enclosed entry fails centre-domain, protected-stock or depth checks", 641 mm² uncut gap, no panic). At corpus tolerance the exact fit is accepted. Whether an exact-fit tool is refused therefore depends on 1 µm of quantisation — the carry-over rule (exact fit refused) should be made tolerance-explicit in the shared entry check.
- All 144 plans returned (no panics).
