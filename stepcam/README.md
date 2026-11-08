# stepcam: STEP to CAM in the browser

Open a STEP file, get toolpaths and G-code, and watch a cutting simulation. Everything runs in the
browser: specify-core (WebAssembly) recognises features, step2cam plans them, camlib (WebAssembly)
makes, checks and posts the toolpaths. See `../AGENTS.md` for the direction.

This is our copy of [pzfreo/step2cam](https://github.com/pzfreo/step2cam) (Apache-2.0, see
`LICENSE`) taken at 79d4ef3, with our changes:

- **Second-side roughing** (`rust/src/plan.rs`, `"plan": {"second_side": true}` in the tool
  library): pockets that open away from the first setup are roughed from the opposite setup,
  which also faces off the bottom stock and the web left by the first side.
- **Planning options in the tool library** (`"plan"`: `margin`, `top_stock`, `bottom_stock`,
  `skin`, `rough_from`, `second_side`), read by `rust/src/lib.rs`. The page's Setups stage
  changes them per job.
- **Cutting simulation** (`demo/sim.js`): stock as top and bottom height fields, cut by every
  feed move, shown in the Simulate stage. Exact for top and bottom setups; side setups are not
  simulated.
- **The page** (`demo/`): one workspace in five stages (Part, Setups, Operations, Simulate,
  Post), with a job tree, one three.js viewport with layers, an inspector and a timeline. Keys 1
  to 5 switch stage, space plays, Escape clears the selection. The redesign plan is
  https://claude.ai/artifact/7zNVpxNxixPEcM7coZucgN.
- **Changes per operation** (`"overrides"` in the tool library, by operation id, read by
  `rust/src/job.rs`): a tool in place of the library's pick, and stepdown, stepover,
  allowances, peck, thread passes, rpm, feed and plunge. Each program reports what its
  operations were cut with as `settings`. The page edits these in the inspector, keeps them per
  STEP file in the browser, and saves and opens them as a `.job.json`; Ctrl+Z undoes.
- `wasm-opt` is off in `rust/Cargo.toml` (binaryen's download is blocked in our cloud sandbox).

Send fixes that are not chipwise-specific upstream.

## Build and run

Needs Rust with the `wasm32-unknown-unknown` target and `wasm-pack`.

```bash
stepcam/demo/build.sh && python3 -m http.server -d stepcam/site 8790
```

Native, without a browser (the analysis and mesh come from `specify-core analyse` / `mesh`):

```bash
cd stepcam/rust && ./fetch-camlib.sh && cargo run --release --example process A.analysis.json A.mesh.json ../demo/tools.json
```

## Samples

- `samples/two-sided-block.step` (made by `two_sided_block.py`, build123d): a 90 x 60 x 20 block
  with pockets and holes on both sides; two setups, facing on both.
- `samples/plate.step`: specify-core's test plate.

`demo/tools.json` holds **placeholder tools and cutting data**, not for the real machine.
