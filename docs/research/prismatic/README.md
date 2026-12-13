# Locating plate · single-setup milling study

[Machining and UX review](review.md) · [Alternate Workbench job](shop-trial.chipwise.json) · [Floor patterns](finish.md) · [Leads](entry.md) · [Finishing order](order.md)

[Open the STEP](plate.step) · [Workbench job](plate.chipwise.json) · [Operation recipe](recipe.json) · [Width experiment](width.md)

The 88 × 58 × 18 mm plate has a recessed locating boss, a stepped seat,
a keyway, an open edge relief and four through holes. All features are
accessible from +Z. The aluminum blank starts at 88 × 58 × 19 mm.
Its outside and bottom are already to size. The simulated XYZ mill uses
a vise with parallels and 6 mm beneath the stock. The job uses the lower
left corner of the **bottom** of the plate as its origin. This is a test
of a modeled setup. It does not establish workholding, cutting loads,
controller performance or machining acceptance on a physical machine.

Open the saved job in Workbench and supply the matching STEP if prompted.
Keep the original STEP bytes with the job. Regenerating the STEP from the
[CAD source](plate.py) can change its identity and face numbering.

## Why the plan uses five tools

| Order | Tool | Work |
| --- | --- | --- |
| 1 | 25 mm face mill | Face the deck and boss top together. |
| 2 | 8 mm flat | Clear bulk stock with Adaptive Wavefront and reserve the bore locations. |
| 3–5 | 4 mm flat | Rest rough the lower pocket and keyway against incoming stock. Finish the keyway floor and walls. |
| 6–12 | 6 mm flat | Offset the lower floor and shelf from the outside in. Finish both wall levels and the boss. Profile the open relief and finish its floor. |
| 13 | 5.5 mm drill | Drill all four through holes. |

The boss leaves 7 mm at its closest approach to the inner wall. The
8 mm tool cannot enter that passage. The keyway is 8 mm wide with R3
corners. The two Adaptive operations use calculated spacing and a 15%
engagement cap. The first resolves to 1.2 mm spacing, the second to
0.6 mm. Their respective 14 and 7 mm stepdown limits are ceilings.
Floor elevations and remaining stock determine the actual axial passes.

The [standalone width study](width.md) changes one or both settings on a
separate 6 mm roughing operation. A manual stepover can change the
calculator's depth recommendation even when the engagement cap still
limits the advancing width. The plate has discrete steps and vertical
walls, so the tapered-pocket depth-first optimization offers no advantage
here.

## Checks that changed the plan

1. Drilling into a blank directly on the simulated table was refused.
   The final setup models clearance under the holes.
2. The 4 mm parallel finish at the bottom of the recess left only four
   complete rows after a clearance retry. A vertical stock ray at
   (42.98, 32.7) near the witness ended at Z6.15 instead of Z6.
   The coarse replay summary did not flag that layer. A separate
   flat-end sweep check found 809.15 mm² uncovered more than 0.1 mm
   inside the nominal floor. An outside-in offset with the same cutter
   still missed 74.64 mm². Both trials were rejected.
3. The 4 mm tool has a 12 mm flute length and a 6 mm shank. The boss
   rises 12 mm from the floor, so the wider shank reaches the boss top
   on close passes. This fits the clearance failure, although the retry
   did not retain the exact component witness. A 6 mm cutter with 22 mm
   of flute clears the passage and completed independent zigzag and
   offset trials. The selected plan leaves 0.035 mm radially on the
   stepped floor passes and keyway for the following wall profiles.
4. A blend request still produced exact-path motion. The saved job
   explicitly uses exact path. The two Adaptive operations account for
   most of the difference between programmed feed time and modeled time.

## Final replay and inspection

On the shared NixOS Ryzen 5950X host with two Rayon workers, a fresh
plan took 23.56 s, verification 3.73 s and posting 0.017 s in one run.
All 13 operations were emitted with no operation or linker-pass omissions,
holds, sampled gouges or collisions. The drill has an authorized-removal
note. The roughers recorded 116 and 14 intermediate gaps. Subsequent
operations read their actual remaining stock.

| Measure | First complete trial | Selected plan |
| --- | ---: | ---: |
| Decoded motion | 21:31 | 18:42 |
| Exact-path XYZ model | 45:38 | 43:20 |
| Uncovered lower floor more than 0.1 mm from its boundary | 809.15 mm² | 0 mm² |

The model includes the cost of frequent direction changes. Adaptive
accounts for 85% of the modeled time. Neither estimate is a measured
cycle time.

On the 0.2 mm grid, 121,290 interior vertical samples agreed within
0.05 mm. The inspection treats the 0.1414 mm half-cell diagonal around
XY boundaries separately. The horizontal check excluded levels within
0.15 mm of horizontal faces. All 79,690 sampled wall crossings matched,
with at most 0.024 mm normal stock left and no measured overcut. All
10,080 bore chords matched. No checked plane had uncovered interior
area in the separate flat-end sweep check.

The Workbench saved-job endpoint reproduced the 697,412-byte program
with SHA-256 `85701e92b07c4697bad27c46de8df539a166def755be893b97108af77cbb724e`.
The browser displayed the setup and vise. A separate saved copy retained
a keyway stepover edit after reopening. File-picker interaction was not tested.

## Reproduce

Use a scratch checkout at the measured kernel revision `f41b927b7` with
this folder available. Run from the repository root in the development
shell. The driver uses only simulation and file output.

```sh
study=docs/research/prismatic
out=$(mktemp -d)
cp "$study/plate_plan.rs" crates/chipwise/examples/plate_plan.rs
CW_PLATE_EXPORT=1 RAYON_NUM_THREADS=2 cargo run --locked --profile quick \
  -p chipwise --example plate_plan -- "$study/plate.step" "$study/recipe.json" "$out"
python3 "$study/inspect_stock.py" --self-test
python3 "$study/inspect_stock.py" --z-tolerance-mm .05 --vertical-only "$out/stock-grid.json" "$out/stock-runs.csv"
python3 "$study/inspect_stock.py" --z-tolerance-mm .05 "$out/stock-grid.json" "$out/stock-runs.csv"
python3 "$study/floor_check.py" "$out/motion.csv" '{"31":25,"5":8,"3":4,"4":6}'
python3 "$study/workbench_job.py" "$out/plate.job.json" "$study/plate.step" "$out/plate.chipwise.json"
```

The floor check uses Shapely 2. Its argument maps the flat tool numbers
in this job to diameters in mm. It sweeps the sampled centre lines at
each floor elevation and reports the remaining area before and after
excluding a 0.1 mm edge strip. It ignores drills and sloping cuts.
The separate ray inspection compares retained material to analytic
features, distinguishing boundary samples and interior errors. Neither
method proves continuous coverage between samples.
