# S2 adaptive clearing experiment

This spike is archived: it builds against upstream camlib, whose pin and patches
were removed from the repository on 2026-12-10. To run it, check out a commit
before that removal (for example 457a7ed1) and materialize camlib there with
`python3 cam/scripts/fetch_camlib.py --port-source`. The spike is a standalone
Cargo workspace.

```sh
nix develop
cd cam/spikes/s2-adaptive
cargo test --release --locked
cargo run --release --locked -- all
```

In a managed sandbox with a read-only Nix cache, use
`XDG_CACHE_HOME=/tmp/chipwise-s2-nix-cache nix develop`. The first release
build includes camlib. Each matrix row runs in three fresh workers. Calibration
and independent stock replay add work outside the benchmark timer. The 69-row
rerun took about eight minutes on the M4 Max, with load rising during the run. Allow extra time
on a busy host, including up to two minutes per timed-out worker. The mold
tessellation comes from the repository STEP sample. See
[fixture reproduction](fixtures/README.md) for regeneration.

```sh
cargo run --release --locked -- run pocket-coupon raster32 --target 70
cargo run --release --locked -- run cylinder-band front --metric
cargo run --release --locked -- run mold-levels front-roughing-omit
cargo run --release --locked -- run pocket-coupon front-calibrated --target 70
cargo run --release --locked -- all --output /tmp/s2-recheck
```

| Name | Meaning |
|---|---|
| `front`, `stock-front` | Native cap = min(2 × evaluator aim, 170°). At a 90° aim the straight-wall equivalent is limited to 85°. |
| `front-unconverted`, `stock-front-unconverted` | Earlier cap wiring, retained as a labelled control. |
| `front-calibrated` | Bounded native-cap search for the closest measured p95. The screen uses radius / 48 with 2° bins. The two best candidates use the full replay, and all sampled caps are in the JSON and summary. The tilted 70° row reuses the unrotated section's cap. |
| `front-roughing-keep`, `front-roughing-omit` | Paired public RoughingPlan runs. Only `omit_empty_cuts` changes within a pair. |
| `raster16`, `raster32`, `raster64` | Planner stock cells per tool radius. Recovery uses a separate fine planner stock replay at radius / 128, with thin-remnant movement emitted as Cut. |
| `raster32-always-stay-down` | Prior B link policy, included in the matrix for the 45° coupon and mold only. |
| `--metric` | Steer on the shell-top footprint and check the intersection of base and active clearance. All rotary rows have independent base and top replays. The native affine adapter can still exceed the common base envelope. |

[Summary tables](results/summary.md) include compact load and time results,
coverage and motion results, the calibration trials, planner failures and the
fixed-chart periodic check. JSON includes full-precision per-level metrics.
Wall time, process CPU, peak RSS and load average are under `timing`. The
shared section build is timed separately. Worker timings exclude calibration,
independent replay and plotting.

The evaluator separately rasterizes permitted centres at tool radius / 128
and dilates that set by the replay footprint. Material outside the dilation
is reported as unreachable at that resolution. Counts use four-connectivity
and wrap across rotary seams. A raster level fails if the primary replay
still finds reachable cells, a link removes material in either replay, or a
cut violates the radius requirement. All rows flag measured outside-allowed
cutting. Reachable counts near tangency depend on replay resolution. Cut phase
tables report main clearing, recovery and combined metrics. The 5° fractional
patch gate is reported separately from the grazing diagnostic.

Entries report counts and projected area removed for helix, plunge,
stock-edge and ramp. The common timing model uses the actual section stepdown,
3° for ramp and helix at 600 mm/min, and 300 mm/min for axial plunge. The
coupon uses 4 mm stepdown. Chart XY entry length, stock-edge motion and
retracts are represented separately. Engagement and removal are two-dimensional
replays, including the base and top footprint checks on a rotary shell.

Both kernels price stay-down travel against a lift using rest-to-rest
connections. B considers bounded A* routes on cleared cells and exact
cut-history paths. A† is the replay-screened post-pass for native links.
The A† screening is benchmark-side. Native planning CPU excludes it.

`all` keeps 69 JSON metric files and 62 compact SVGs in 2.56 MB for this matrix.
`run` includes the raw path, entry events and cut run tags. The summary verifies identity of the tilted duplicates, whose
SVGs are omitted. Display vertices snap to the pitch printed on the figure,
sampled chord pixels decimate repeated movement, and adjacent cells of the
same colour share one SVG run. The display tolerance is up to `sqrt(2) × pitch`
in chart space. Overlapping cutting paths retain the highest engagement
colour. Magenta crosses mark lift destinations and dashed blue lines mark the
displayed seam. These display operations leave the measured paths unchanged.
