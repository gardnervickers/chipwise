# S5 run 2

Build and replay the existing Bracket dump from this directory.

```sh
XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache nix develop -c cargo build --release --offline -j 6
target/release/s5 plan ../../../target/s5/bracket out/run2
target/release/s5 compare ../../../target/s5/bracket out/run2
```

The cache override keeps Nix's fetcher locks in a writable location in the
managed workspace. Each `level-N-after.json` contains the incoming-chord
`after_path` and the planner's gaps, fallbacks, finish stretches and timing.
Comparison replays both paths and uses a common viewport for the paired images.
The dump repeats one operation-wide baseline plan time in every level and
sometimes includes a level's section-preparation time. Comparison preserves both
fields and counts the operation-wide time once.

The planner traces the Euclidean distance to occupied cell centres through
the sweep-update band. It orients the contour by the low-distance side and
moves samples along their smoothed normals. Width fitting uses a field-gradient
ray, the circular-front engagement relation and three feedback steps with the
forward-arc gauge. The planner owns its coarse stock, its finer angular-probe
stock and the undo journal for a rejected chord. The evaluator initializes and
stamps its own stock from scratch. Timings play no part in path selection.

Large new sweeps take priority over cleanup fragments that would spend a lift
for little stock. Closed seams can blend over a revolution while the chord
guards admit them. Open faces can use exact straight rails when the classified
edge and material field support them. A separate clearance mask overestimates
remaining stock for the 0.05 mm link-margin test. A lifted entry must also start
at a cleared disc. Recorded enclosed entries retain their original motion kinds
and supply the initial footprint.

The planner can leave gaps at corners, walls, and narrow or disconnected stock
where its finite set of guarded candidates finds no continuation. Fine-raster
residue locations include tiny scallops and stock the cutter cannot reach.
Trochoids use a bounded local ridge estimate with a finite descending pitch
search. Progressive corner arcs and wall rails are attempted when wider cuts
stall. Bracket does not exercise every entry, spiral, or clearance-ridge case.
