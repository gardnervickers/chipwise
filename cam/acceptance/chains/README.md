# Chain-selection acceptance coupon

This single-setup coupon was authored independently of the CAM implementation.
The original solid, parametric generator, and expected cutting geometry are
in this directory. [Geometry and setup](EXPECTATIONS.md)

Run against a local workbench with a fresh, disposable workspace for each
binary. The harness uploads one STEP and runs the selected recipes in one job.
Use `--chains` for structured chain targets. Omit it to compare older
individual edge IDs where available.

```sh
nix develop -c cargo build --locked --release -p chipwise-cam-server
RAYON_NUM_THREADS=1 target/release/chipwise-cam serve --port 8837 --workspace /tmp/chain-coupon-jobs --event-log-dir off
```

In another shell, from the repository root:

```sh
nix develop -c python cam/acceptance/chains/check_coupon.py http://127.0.0.1:8837 /tmp/chain-coupon-release --chains --group qualified --skip-default
```

The harness records operation snapshots, verification, post receipts,
LinuxCNC programs, and posted-motion checks. A recipe fails if an expected
operation refuses, skips, lacks posted motion, or misses a geometric check.
The harness records export eligibility separately from preview motion.
Omit `--skip-default` to also capture the automatic proposal and post.

## Release acceptance

`--group qualified` selects these workflows. Qualification requires all of
them to pass for the tested binary.

| Workflow | Exact recipe names |
| --- | --- |
| Trace open and closed paths, reverse direction, and shorten an existing pick | `recess-trace`, `recess-trace-partial`, `recess-trace-reversed`, `slot-trace` |
| Profile by outer faces or closed chain, and profile one side of an open wall at the requested depth | `outline-contour-faces`, `outline-contour-edges`, `open-contour-wall` |
| Reject a declared closed loop that omits one edge with HTTP 422 | `incomplete-closed-contour-rejected` |
| Drill selected bores by feature, face, or rim, including a duplicate rim/feature pick | `two-bores-feature`, `one-bore-face`, `one-bore-rim`, `two-bores-rim-with-duplicate-feature` |
| Rough and finish a rounded pocket from a recognized pocket, floor face, or rim | `pocket-feature`, `pocket-floor`, `pocket-floor-rim` |
| Rough and finish an open recess with a 4 mm adaptive rougher and 6 mm floor and wall finishers | `recess-floor-em4`, `recess-floor-rim-em4` |
| Mill the angled slot by floor face or rim | `slot-floor`, `slot-floor-rim` |
| Chamfer an exterior open edge and full interior bore and pocket rims | `outer-chamfer-open`, `bore-chamfer-single`, `pocket-chamfer` |

## Final verification

The final merged acceptance binary had SHA-256
`90decb46f380912acaf9fc835e06732537235d3a8ed892fd223f5eac2f40fcfd`.
All 22 recipes in `--group qualified --chains --skip-default` passed, including
35 posted operation motion checks and the expected HTTP 422 refusal for
malformed closed topology. The Ø4 recess rougher kept 0.20 mm wall and
0.15 mm floor allowances with the original Ø6 finishers. Both target forms
posted Z −3.85 mm for roughing, −4.00 mm for floor finishing, and −3.95 mm
for wall finishing, with no radial overcut detected.

The bore chamfer covered 720 of 720 half-degree bearings, a full 360°.
The pocket chamfer covered all 844 straight-side samples and all 724
corner samples. Both posted at Z −0.21 mm with no limited or deferred
edges. The pocket preparation had zero wall and floor allowance and
passed all four wall tangency checks. The workbench reported overall
machining coverage as incomplete for the isolated recipes. These results
establish the requested posted motion for each case.

## Historical comparison trials

`--group all` runs every release and comparison recipe. The `edge` and
`feature` groups remain available. Repeat `--only NAME` to target several
names in the same job. For example:

```sh
nix develop -c python cam/acceptance/chains/check_coupon.py http://127.0.0.1:8837 /tmp/chain-coupon-comparison --chains --group all --skip-default --only recess-floor --only recess-floor-rim --only recess-floor-em4 --only recess-floor-rim-em4
```

| Exact recipe names | Comparison and observed outcome |
| --- | --- |
| `recess-floor`, `recess-floor-rim` | Original 6 mm adaptive rougher and 6 mm finish tools. The original live server posted the face-picked recipe. Earlier issue binaries `f9226713`, `ec6eaca5`, and `85abc743` consistently refused wall finishing for both target forms. The latter two also refused floor finishing on incoming-stock engagement after posting roughing. |
| `bore-chamfer-single-wide` | Increases the selected bore bevel from 0.20 to 0.50 mm with the original 6 mm chamfer mill. Binary `85abc743` skipped it on cutter clearance. |
| `bore-chamfer-single-cm4`, `pocket-chamfer-cm4` | Uses the catalog's 4 mm long-reach chamfer mill at 0.20 mm. Its 90° included angle and 0.5 mm tip diameter match the 6 mm reference mill. Both alternate operations skipped on binary `85abc743` without posting chamfer motion. |
| `slot-alternate` | Uses 4 mm adaptive and floor finishing followed by 6 mm wall finishing on the slot. The alternate posted all three passes on binary `ec6eaca5`. |

The reference Ø6 internal chamfers skipped on clearance certification on
binary `85abc743`. Binary `1eae55cd` posted partial cuts. The bore
posted four separated arcs covering 264 of 720 half-degree bearings.
The pocket posted the middle of four rounded corners and left the
straight tracks uncut. These diagnostic results predate the full
coverage recorded above.

The fixed edge and face IDs refer to the checked-in STEP. Regenerate it with
`cad run generate.py` from this directory and recheck the IDs if the CAD
kernel or export version changes. Isolated targeting cases use no workholding.
These checks compare offline program geometry and leave physical machining
acceptance open.
