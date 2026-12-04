# S5 run 22L10

The tracker emits cutting motion on all 36 cutting levels in both link modes. All 37 scopes pass strict posted coverage, including the empty centre domain at Mold L16. Each mode decodes 116,525 of 116,525 nondegenerate source cuts, records six zeros on every level, and exits 0 in production camcheck on Bracket, Mold and Manifold. [Whole-part results](whole.md)

## Link choice

The merge's second parent is exactly `d77638bb`. With link choice off, path and inter-level transfer bytes match the pre-merge build on 37/37 levels. Both modes preserve ordered cut and entry geometry, independently replayed lengths and reachable stock spans across the 37 levels. On the wavefront control, exact-stop non-cutting seconds fall from 142.310 to 124.183 on Bracket, 252.390 to 206.380 on Mold, and 889.246 to 495.822 on Manifold. Manifold's kernel is 844.841 s. All three flag-on camchecks exit 0. The NixOS Manifold run records 1,237 to 157 below-clearance lift groups, or 1,251 to 170 planner-scheduled lifts. Local Mold and Manifold timings differ from the archived Mac figures, with the differences recorded alongside the exact counts. [Independent merge verification](link-choice.md)

## Empty levels and residual regions

Five of the eight empty cutting levels had floor-reaching entries, a cleared bank and a positive selected level. The tracker refused their starts. The other three had fine reachable stock beyond the entry sweep after the centre lattice ran out of active sites. The trace found no empty bracket, undefined selector or axial thickness cutoff in the 20 affected levels. Manifold L0, L2 and L3 had a narrow slot whose existing ramp produced a bank finer than the original centre spacing. [Per-region diagnosis](empty-levels.md)

The finer stencil exposes that bank and lets Auto evaluate the same families as on the coarse grid. In the three measured slot components, the tracker and bites still exhaust their certified start offers and invoke the regional safety net. The run records 56 fallback events per mode. They comprise 39 region switches and 17 wall-finisher calls. Bracket uses none, Mold uses 15 and Manifold uses 41. No operation uses the empty-section replacement.

With link choice on, tracker non-cutting time is 135.125 s on Bracket, 237.201 s on Mold and 415.429 s on Manifold. Reachable residue is 38.153, 904.342 and 1,042.453 mm² respectively in both modes, compared with 38.153, 4,282.427 and 8,336.602 mm² in the 22L9 tracker run. Every scored level reaches at least 90% in the independent area replay. The minima are 99.169% at Bracket L2, 90.271% at Mold L1 and 91.294% at Manifold L7 in both modes. The ledger carries the sliver, short-pass and wall results for each mode and level. [22L9 comparison](../run22L9/whole.md) · [22L10 measurements](whole-operations.csv)
## Tracker changes

Width-based Auto, posting mending and the certified bridges stay enabled in the tracker arms. The cleared-side turn stays off. The closed-region entry search runs before solving. An existing ramp or accepted relocated entry supplies a cleared bank. An enclosed component whose bank fits between coarse stations gets one local finer stencil at the same scheduled stock state. The tracker picks Wall or Poisson on that stencil with the existing width rule. A Poisson pass can start on a certified cleared entry bank after the exterior offers are exhausted. The approach and every removing chord still pass the scheduled-stock and intrinsic-chart checks. Thin floors can use the existing entry-rail recovery.

The regional trigger is **90% of reachable post-entry stock removed**, estimated from the planning raster. The denominator is the fine stock within a cutter radius of the starting component's centre sites. If a tracker and bite retirement occurs below the floor, the remaining members of that component go through the default wavefront planner with its own iteration budget. Existing certified sweeps remain in the schedule. A section with no floor cut can trigger the same switch earlier. A separate fine reachable-stock check at the end also gives the default wall finisher a chance when wall stock lies between centre sites. The wall check covers the section as a whole. These thresholds trigger recovery attempts. Independent posted replay measures the resulting coverage.

If the posted-path assembler still has no nondegenerate floor cut in a nonempty centre domain, it tries default wavefront with the same committed stock prefix and replaces the tracker schedule when all the default's sources certify and some floor cutting survives. Posting tracks and validates the retained schedule.

## Measurement method

Each sample ran as a complete chronological operation. The frozen production camcheck executable posted and decoded the first of three runs for each arm. Meaningful source cuts include certified removal-free fed aliases, which require matching decoded endpoints. Strict posted coverage also requires zero engaged fed link length, wrong-direction cutting, rapid contacts, entry violations, omitted cut chords and omitted entry chords. Mold L16 is the empty centre-domain scope. The independent replay reports residue, slivers, wall length above tolerance and removing passes shorter than three tool diameters.

The exact-stop clock uses the pinned production G61 post. Blended seconds are the independent replay estimate. Non-cutting sums fed links and rapids, while entry seconds are separate in the ledgers. The operation plan time is the minimum of the sums of per-level timers from three release runs with four Rayon workers. The level ledger gives the minimum for each level. The operation ledger also retains end-to-end CLI time and the scheduled, evaluator and posted lift counts. Other jobs were active on the host.

## Section dump guard

The recorder and stock planner register through `targets::ROUGHING`. The strategy match uses the adaptive and pocket values from the spec settings and retains the automatic and offset aliases. Main's literal lexer counted four matches in the original file and zero after the edit against its allowance of zero. Both `operation_kind_literals` integration tests passed. The ignored Bracket `s5_section_dump` test passed its recording-versus-stock span equality assertion, and its seven dumped source paths and section payloads matched the frozen inputs.

The focused release planner tests passed 44 cases with one fixture test ignored. The run used the project Nix shell for builds and checks.

## Checkpoints

| Work | Commit |
| --- | --- |
| Exact link-choice merge | `bac3c209` |
| Empty levels and low coverage measurements | `c6dabdae` |
| Tracker recovery and coverage floor | `d24e3caf` |
| Independent merge verification | `735f31df` |
| Whole-part rerun | `6cbc939c` |
| Section-dump guard | `9de31dd1` |
