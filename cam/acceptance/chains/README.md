# Chain-selection acceptance coupon

This single-setup coupon was authored independently of the CAM implementation.
The original solid, its parametric generator, and the geometry expected from
a normal cut are in this directory. [Geometry and setup](EXPECTATIONS.md)

Run the harness against a local workbench serving a disposable jobs directory.
It uploads its own STEP for each group and saves all results to the output
directory. Set `--chains` for structured chain selections. Omit that switch
to compare against the older list of individual edge IDs, where available.

```sh
nix develop -c cargo build --locked --release -p chipwise-cam-server
RAYON_NUM_THREADS=1 target/release/chipwise-cam serve --port 8837 --workspace /tmp/chain-coupon-jobs --event-log-dir off
```

In another shell, from the repository root:

```sh
nix develop -c python cam/acceptance/chains/check_coupon.py http://127.0.0.1:8837 /tmp/chain-coupon-evidence --chains --group all --skip-default
```

The harness writes the operation snapshot, verification, post receipt,
LinuxCNC program, and geometric motion checks for each recipe with a posted
program. It exits unsuccessfully when an applicable operation refuses, skips
the cut, omits posted motion, or violates a geometric check. Passes for
posted preview motion do not imply export eligibility, which the harness
records from the workbench separately. The contour rejection scenario expects
HTTP 422 when a declared closed loop omits one edge. A separate open-chain
case checks a single wall at explicit side and depth. Use `--only NAME` for a
single recipe or repeat it, for example `--only pocket-chamfer --only recess-floor`,
to run several recipes sequentially in one job.
Omit `--skip-default` to capture the initial automatic proposal, verification,
and posted output before running the authored selections. The pocket chamfer
recipe explicitly finishes the pocket wall and floor to size before requesting
the 0.20 mm bevel. It checks the zero allowances, wall depth, and tangency on
all four sides before crediting the preparation pass, then separately checks
posted chamfer motion along the selected rim.

The fixed edge and face IDs refer to the checked-in STEP. Regenerate the STEP
with `cad run generate.py` from this directory and recheck the IDs if the CAD
kernel or export version changes. Workholding is omitted in the isolated
targeting cases. The motion checks are intended for offline comparison and
do not qualify a program for physical machining.
