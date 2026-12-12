# Where saddle finish errors appear

The shifted-grid low point of the 6 mm Scallop case in [the earlier comparison](2026-12-11-curvature-finishing.md) was already below the design in the linked path. The smallest sampled value changed by less than 0.05 µm between lowering and decoded motion at that XY. In a separate 3 mm experiment, both adaptive raster directions met the same sampled height target. The 40 second difference in simulated cycle time coincided with 39.57 seconds of extra ramping along X.

## Reproduction

On NixOS, with two Rayon threads, build the quick-profile example once and run one fresh process per case. The following captures each JSON record and Linux peak resident memory in KiB. Run inside the project development shell from the repository root.

```sh
export RAYON_NUM_THREADS=2
cargo build --profile quick -p chipwise --example saddle
python3 - <<'PY'
import json, os, pathlib, subprocess
metadata = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version=1", "--no-deps"]))
binary = pathlib.Path(metadata["target_directory"]) / "quick/examples/saddle"
for case in ("scallop", "x", "y", "uniform"):
    with open(case + ".json", "w") as out:
        p = subprocess.Popen([binary, "--probe", case], stdout=out)
        _, status, usage = os.wait4(p.pid, 0)
        p.returncode = os.waitstatus_to_exitcode(status)
        if p.returncode:
            raise SystemExit(p.returncode)
        print(case, usage.ru_maxrss)
PY
```

Measurements used the engine at `fec6dc65` with the probe changes, before the periodic seam fix. The two-patch STEP, custom zero origin, top axes, relative blank, PM728VT and post are identical across cases. The mesh has 128 triangles and nominal deflection 14.70 µm. The benchmark uses the same verification and release checks as the [direction study](2026-12-11-saddle-direction.md). Each process plans cold, renames the STEP reference, replans, verifies and posts. Cold and edit milliseconds cover only the two plan calls. RSS includes the full process through measurement. These single runs shared a machine with other builds.

## Signed vertical error at the sampled lows

The 6 mm Scallop probe uses a nominal 10 µm target. The reference height is `0.04xy` in mm. The columns show height minus design in µm at the same XY on the 0.125 mm replay spacing. The mesh column uses the highest intersecting triangle. The other columns evaluate the swept lower hemisphere of a ball along linked cutting curves, lowered motion and decoded motion, with 0.5 µm chord tolerance. Sampling rotates neither the axes nor the ball.

| Grid offset in cells | XY in mm | Mesh | Linked | Lowered | Decoded |
|---|---|---:|---:|---:|---:|
| 0.50 | −1.650, −4.850 | −8.854 | −3.546 | −3.564 | −3.515 |
| 0.25 | −1.675, −4.775 | −12.902 | −3.827 | −3.862 | −3.813 |

At replay spacings of 0.500, 0.250 and 0.125 mm the shifted-grid penetration was 3.786, 3.786 and 3.813 µm. The centered high reached +46.594 µm at (−4.95, 4.95) mm. The two grids measured 1.838 mm³ excess each, and zero sampled area above 50 µm. Interior peak relief reached 17.971 µm with 53.0% bracket coverage, missing the target. Scallop has no fixed cross-feed axis.

At both lows the mesh itself is below the design. Contact can occur away from the probe XY, so the mesh error there cannot by itself establish a cause. The first observable swept path already contains the dip. Location and linking are combined in that path. The observed submicrometre changes between stages are smaller than the chord tolerance. These measurements cannot certify a tolerance violation.

## Cross-feed and continuity

All three 3 mm cases ran at the same 10 µm target. X and Y use the same curvature rule with different guide directions. Uniform uses the X direction with uniform normal-offset rows. Each had zero sampled penetration and zero area more than 50 µm above design on both grid phases at all three replay spacings. At the finest spacing all eleven perpendicular transects had full sampled sweep and bracket coverage with zero wide gaps. Pooled X and Y traces instead reported 48, 46 and 41 wide brackets respectively. The original selector still uses pooled measurements.

| Case | Rows | Cross-feed peak µm | Shifted excess mm³ | Machine s | Lowered ramp s | Lowered runs |
|---|---:|---:|---:|---:|---:|---:|
| X | 31 | 9.544 | 1.823 | 129.54 | 45.27 | 2 |
| Y | 31 | 9.549 | 1.828 | 89.42 | 5.70 | 1 |
| Uniform | 30 | 10.334 | 1.848 | 88.81 | 7.61 | 1 |

Only X and Y met the sampled peak criterion. A run counts consecutive tool-bearing cutting moves, including entries, separated by non-cutting motion. Every lowered move below peak programmed feed had ramp intent. On this base the decoded feeds below peak were untagged. Their totals matched the lowered ramp times to within 0.002 s per case. The decoded run counts were 3, 1 and 1. Missing tags can change that classification. The benchmark reports the two clocks and role sets separately.

| Case | Cold ms | Edit ms | Peak RSS KiB |
|---|---:|---:|---:|
| Scallop | 1069 | 572 | 64144 |
| X | 506 | 249 | 70692 |
| Y | 520 | 219 | 69372 |
| Uniform | 374 | 173 | 57728 |

The [existing narrow-gouge control](../../crates/chipwise/examples/saddle/reference.rs) passed both phases. Finite probes can miss defects. Mesh resolution remained fixed because the downstream STEP constructor exposes no independent tessellation control. Further work includes changing that resolution independently of replay spacing, isolating the pre-link locator, fixture-aware coverage, and the indexed and continuous comparisons in [#378](https://github.com/gardnervickers/chipwise/issues/378). All results are simulated.
