# S1 surface distance for scallop finishing

Work in the project Nix shell. The spike is a standalone Cargo package
with its own lockfile and ignored `target/`. The selected mold tessellation
comes from the frozen chipwise-geom fixture. No STEP kernel is needed.

```sh
nix develop
cd cam/spikes/s1-scallop
cargo test --release --locked
s1_timed=$(mktemp -d /tmp/s1-timed.XXXXXX)
s1_replay=$(mktemp -d /tmp/s1-replay.XXXXXX)
cargo run --release --locked -- all --output "$s1_timed"
cargo run --release --locked -- all --trials 0 --output "$s1_replay"
python3 verify_results.py "$s1_timed" "$s1_replay"
```

For read-only default caches, start the shell with
`XDG_CACHE_HOME=/private/tmp/chipwise-s1-nix-cache CARGO_HOME=/private/tmp/chipwise-s1-cargo nix develop`.
Timed rows default to three fresh release workers. The planner is serial.
Replay uses four Rayon workers. The two independent runs took 1,215 s
with timing and 519 s with timing disabled on the shared M4 Max.
They ran concurrently. One-minute load from timed workers ranged from
3.88 to 11.24. One-, five- and fifteen-minute load and peak RSS
accompany each worker.

```sh
cargo run --release --locked -- run mold mesh --work-edge 0.4898979485566356 --output /tmp/s1-probe
cargo run --release --locked -- run mold h2 --work-edge 0.4898979485566356 --bridge-seams --output /tmp/s1-probe
cargo run --release --locked -- run ramp mesh --tess strip --weld 0 --output /tmp/s1-probe
cargo run --release --locked -- run lobe-point mesh --tess good --refine 4 --diagnostic-levels --output /tmp/s1-probe
cargo run --release --locked -- run ramp-point h2 --tess unstructured --refine 4 --heat-m 4 --distance-only --diagnostic-levels --output /tmp/s1-probe
cargo run --release --locked -- run sphere h1 --tess good --refine 4 --local-heat-time --distance-only --diagnostic-levels --output /tmp/s1-h1-local
cargo run --release --locked -- run sphere h1 --tess good --isolate-remesh --distance-only --output /tmp/s1-h1-isolation
cargo run --release --locked -- tune --output /tmp/s1-tune
cargo run --release --locked -- tables results
```

| Option | Meaning |
| --- | --- |
| `--tess good\|cad\|strip\|unstructured`, `--opened`, `--weld MM`, `--refine N` | Analytic tessellation, open face seams, weld tolerance, and analytic sampling refinement. The unstructured ramp and lobe cases keep their seams closed. |
| `--work-edge MM` | Shared conforming working-mesh edge cap. The matrix uses one nominal stepover. |
| `--true-boundary`, `--bridge-seams` | Filter candidate CAD seams out of boundary sources. The bridge option additionally stitches confidently matched subedges before subdivision. |
| `--heat-m M`, `--heat-time-mm2 T`, `--local-heat-time` | Diffusion multiplier relative to the working mesh, explicit physical time, or a multiplier relative to the solver's own triangulation. |
| `--bc neumann\|dirichlet\|average` | Boundary condition for the heat step. |
| `--grid H`, `--band W`, `--second-order` | Grid spacing, half-width, and upwind scheme for F. |
| `--distance-only`, `--diagnostic-levels` | Field and local gradient only, or add physical isolines without cutter replay. |
| `--swept-metric`, `--isolate-remesh` | Tilted tool envelope metric, or H1 analytic pre-/post-transfer control. |
| `all --retime` | Refresh worker timings on a complete existing matrix and preserve oracle receipts and figures. |

Solvers are `h0`, `h1`, `h2`, `f` and `mesh`. Use `f --second-order` for F2. The `parallel` control
independently drops a ball along Z. `refined` and `refined-mesh` apply H2 and
mesh marching on a remesh with a quarter of the nominal H1 edge length.
The mold reference fields are transferred to the working indices used in
their comparison. `ramp-point` and `lobe-point` have interior point sources
with exact developed-surface distance. Their unstructured controls use
deterministic staggered and jittered points with chart-space Delaunay flips
subject to the chordal budget. Use `tables` to render the sensitivity and
convergence tables from an existing result directory.

A numerical failure has a stage and message in JSON and a figure. At least
one field and residual figure per primary case and solver is kept whenever
replay succeeds. Open strip rows are distance/topology diagnostics, with
isolines where a finite field permits them. Successful minor sweep figures
are omitted. The shared guide and replay computations use full precision.
The published bundle is 4,757,774 bytes and includes 624 JSON receipts
and 141 SVGs.
Published numeric metrics use seven significant digits. Solver settings
retain their original precision. Each case has a `geometry.json` catalogue
of shared mesh receipts. Individual rows use `mesh.geometry_key` to refer
to the catalogue. Worker receipts retain individual load, RSS, and total
planner times alongside the aggregate phase medians. The marked boundary map holds the full
original edge receipts. Mesh mold controls retain weighted fit statistics
by face. Every mold replay retains fit distributions and patch locations. Plot decimation affects the figures only.

[Decision record](../../design/multiaxis/spike-s1.md) · [Results and sensitivity tables](results/summary.md)
