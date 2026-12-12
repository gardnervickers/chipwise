# Adaptive engagement sampling (#493)

Run from the repository root on a quiet host.

```sh
nix develop -c cargo run --locked --profile quick -p chipwise-loads --example benchmark -- 9
```

The [benchmark](../../crates/chipwise-loads/examples/benchmark.rs) calls
`analyze` on fresh stock each time. It times replay, engagement, load evaluation
and rate advice. File I/O, rendering, fingerprint checks and metric extraction
are outside the timer. Each case gets one warmup per method followed by nine
rotated trials. The [CSV](2026-12-12-adaptive-engagement.csv) reports median
wall time on an Apple M4 Max. Every method returned the same final stock
fingerprint within each case.

The cutter is the 6.35 mm three-flute example at 3000 RPM and 2 mm depth.
Each method uses the same 0.1 mm stock pitch, 0.25 mm axial step and 88
angular samples. Fixed spacing is 0.4 mm. Adaptive keeps those midpoints and
refines to 0.05 mm around changes. Dense uses 0.05 mm everywhere. The fine
uniform grid is a comparison, not a continuous or physical reference.

## Interpretation

The normal rib crossing demonstrates why the whole-path maximum can be
misleading. Two cuts leave a 0.25 mm rib. A 0.15 mm block starts the crossing
and the following block finishes it. At 300 mm/min the slot passes dominate
the global peak, yet fixed spacing underestimates one crossing move by
35.93 N. Adaptive reduces the shortfall to 0.022 N. At 450 mm/min the
fixed run detects only one of two moves above the illustrative 105 N force
limit. Adaptive and dense detect both.

`max_move_under_n` is the largest positive dense-minus-observed peak over
corresponding lowered moves. It ignores overestimates. `force_over_mm`
weights each above-threshold force by the travel it represents. On the fast
crossing, adaptive estimates 0.228 mm above the limit and dense estimates
0.213 mm. Agreement on the number of overloaded moves does not imply the
same threshold crossing time. Power and torque percentages in the CSV are
independent maxima across samples. Their numerical agreement here follows
from the example spindle curve at the selected RPM.

The steady coupon deliberately starts inside stock to isolate constant
contact. The sweep includes the cutter's initial footprint while the
contact integral includes only travel (16 × 6.35 × 2 = 203.2 mm³).
Use the outside-entry multi-pass case for volume comparisons. Its
analytical removal is 520.8 mm³. The dexel sweep gives 519.2 mm³.
Neither this geometric check nor the timing benchmark validates the force
coefficients on a machine.
