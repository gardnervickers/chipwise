# Stock reuse and cold planning, December 11

Measurements use the shared NixOS build slot, the Cargo `quick` profile and two Rayon workers. The starting point is `1101dce4`. Temporary timing probes ran outside the permanent test suite. These are planning measurements. They exclude posting, simulation, machine acceptance and time spent in the build queue.

## What an unchanged operation can reuse

[The earlier stock study](2026-12-10-incremental-stock-and-cam-traces.md) describes the page dependencies. Three cases have different proofs.

* **Same material, different cutting history** ([#214](https://github.com/gardnervickers/chipwise/issues/214), [#324](https://github.com/gardnervickers/chipwise/issues/324)). When the operation key including stock content still matches, replay the history questions, trial commits and cutter audits. Material queries, including distance-source questions, are already certified. This assumes immutable snapshots, the builder’s material-fingerprint contract and the existing cache assumptions about digest collisions. Missing or different keys still require page checks or answer replay.
* **Changed material** ([#293](https://github.com/gardnervickers/chipwise/issues/293)). A hole needs the top surface and first tip contact under a round footprint. A straight entry run needs the highest of its widened sample discs. Record those answers at the stock interface. A lower sample can change without changing either plan. For a fed entry, record whether the top relative to the tip falls strictly below the disc limit. Coincident rings on flat tools ask that question once. Sampling positions, edge tolerance, point slope and the subsequent clearance checks stay the same. The full height grid remains a conservative page dependency. If the pages changed, verify the exact extrema or the strict comparison.
* **Reapplying a path** ([#325](https://github.com/gardnervickers/chipwise/issues/325), [#326](https://github.com/gardnervickers/chipwise/issues/326)). Each 16 × 16 tile must match the sweep geometry and live input as before. Omit hits from the sparse solver’s active bins and prepare transverse rows only for sweeps still in use. In a partial hit the solver counts every broad reference and reserves the same row budgets as a fresh sweep. If a ray is the same immutable allocation as the recorded input, the earlier removals are identical. Translate that cut’s source indices once per shared output ray. Keep the old source numbers below the cut’s offset and preserve the uncut sentinel. A ray with different history still takes the full rebuild. Totals and collision attribution are reduced from the actual successor rays in canonical order.

### Why a local box cannot certify every distance question

In `chipwise-dexel/src/stock/planning/boundary.rs`, a remote cut can change the choice between the rectangular mesh, native sampling, compressed slices and a coarse bound. The latter choices include global budgets. Stock triangle faces are anonymous, but the sequence of vertex coordinates is observable. The digest in `chipwise-stockview/src/clearance/reads.rs` checks the visit order. A local ray match alone does not establish that sequence, the nearest-point tie result or a successful mesh build. For different materials these questions keep their original verifiers.

[#324](https://github.com/gardnervickers/chipwise/issues/324) closes this gap for the native contour, the boundary of every cut stock whose lattice and triangles fit their budgets. That contour is one pass through the cells in a fixed order, so each triangle's coordinates and its order relative to other triangles depend only on the classes of its cell's eight corners, and each class only on the three rays through that corner. The nearest-point tie goes to the lowest triangle index, which is that relative order. A boundary read therefore depends on the rays within a pitch of where it reads: the candidate box for a candidate query, and the closed cube with radius equal to the distance to the answer for a nearest-point query, since every triangle outside that cube is farther away. Occupancy and exterior-radius questions keep their existing ray footprints. A source log records these pages, and `StockReadTiles::holds` additionally checks the whole-stock facts read. These are emptiness, whether the boundary stays in the stock box when that box was the answer, and that both stocks' boundaries are native contours (`PlanningStock::native_boundary_triangles`, contoured at most once per snapshot from the kept slabs). The faced box, compressed and coarse contours, a failed mesh and a box answered from the mesh have no footprint, and those logs replay every question as before. A distance source's pages certify its own questions even when other questions in the same plan have no footprint. When every question has a footprint, the plan holds by pages alone.

On a 30 × 20 × 10 mm block at 0.5 mm spacing with a slot, a source log held 500 nearest-boundary questions, 500 occupancy questions and one cutting-history question. Seven fresh candidate views per variant gave median verification times of 29.418 ms replaying all answers and 0.001 ms using a matching precomputed key. This isolates verification. The existing key calculation, the operation and the later stock commit are separate costs.

### Paired stock commit timings

The temporary probe in `cut_tiles/tests.rs` swept a 24 × 20 × 10 mm box at 0.25 mm spacing with a 3 mm flat cutter. It made 40 rows at Y = 0, 0.5, …, 19.5 mm, each with 25 contiguous 1 mm moves from X = 0 at Z = 6 mm. Moving a short corner cut from X = 0.25 to X = 0 changed five tiles. Inserting or repeating it shifted the source offset. Each measurement primed a new tile store on the original predecessor and timed the entire prepared commit on the edited predecessor. Twelve repetitions rotated the three implementations within one process. Each case and implementation was checked against a fresh sweep for every ray, material and cutting fingerprints, removed and remaining volume and collision attribution.

Median wall time in milliseconds, rounded to the nearest microsecond.

| Reused tiles | First source before → after | Blank reused rays | Skip tiles | Skip tiles and translate sources |
| --- | --- | ---: | ---: | ---: |
| 47 / 52 | 1 → 1 | 5.203 | 4.473 | 4.430 |
| 47 / 52 | 0 → 1 | 6.896 | 5.721 | 4.409 |
| 52 / 52 | 1 → 1 | 2.537 | 2.341 | 2.352 |
| 52 / 52 | 1 → 2 | 5.412 | 5.311 | 3.151 |

Skipping tiles saves 14–17% on the two partial hits. With every tile reused, the solver already skipped the sweep, so variation between the first two timing columns there gives a sense of measurement noise. Translating sources saves a further 23% on the partial hit with changed numbering and 41% on the full hit with changed numbering. This keeps the existing source format for engagement, transfer and playback.

## Earlier changes checked against the current implementation

* [#233](https://github.com/gardnervickers/chipwise/issues/233) made boundary construction lazy at `cb4be31f`. In the first Wavefront flip coupon plan, top and bottom facing took 19 and 65 ms, roughing 68 and 166 ms, and rest roughing 533 and 285 ms. These are per-operation plan times from `stock_read_reuse::flip_roughing_edits_replan_only_when_a_link_choice_changes`. The entire test also repeats planning for five edits and checks fresh results.
* [#243](https://github.com/gardnervickers/chipwise/issues/243) skips empty rest levels at `b31a50c5`, skips fragment-only levels at `db404c75` and limits remaining part reads to the grown rest bounds at `2068a856`. The old repeated-gap heuristic was reverted at `bb7171b0` because it serialized work on Manifold.
* [#244](https://github.com/gardnervickers/chipwise/issues/244) has lazy column bounds and cross-ray dependencies at `0b9774d9` in `planning/columns.rs`. A single top at the centre of each column cannot give exact results at other transverse coordinates. As recorded in that issue, the earlier eager implementation increased Bracket sampling from 4.0 to 5.2 seconds. Keep the lazy witnesses and exact fallback.
* [#251](https://github.com/gardnervickers/chipwise/issues/251) estimated only 3–8% total CPU savings from replacing ray histories after profiling showed archive work at 4% on Bracket and 2.8% on the bearing block. Keep the compact archives and live slots. The source translation above only applies when a recorded cut is reused.
* [#252](https://github.com/gardnervickers/chipwise/issues/252) already hashes material in parallel 4,096-ray chunks at `eba59a24`. Unchanged leaves are shared across successors. The cutting fingerprint is requested separately when a planner observes cutting history.
* [#255](https://github.com/gardnervickers/chipwise/issues/255) reduced motion summary on the older bearing-block job from 16.3 to 0.8 seconds at `d906abb8`. That quiet-host CI measurement included a 10.5 second native plan and about 12 seconds to publication. The current authored job and quick-profile native-only measurements below are different workloads.

## Cold preview and edit measurements

For [#76](https://github.com/gardnervickers/chipwise/issues/76) these are single native preview measurements, with the machine also serving the other build slots. The one-minute load was 6.5–7.8 when each cold run started. Each row uses one fresh `Planner` after STEP analysis. Bracket, Mold and Manifold use `with_suggested_setups` on `Job::default()`. Bearing block uses `read_job_file` with `cam/samples/bearing-block.job.json`. The timed call is `plan_preview_with_registry` with the server’s application registry, stopping before any publication work. The probe and the flip measurement above included the sparse tile mask, the operation-key shortcut and round contact heights. They predate the shifted-source and entry changes.

All times in seconds. The last two columns time the calls to `material_fingerprint` and `cutting_fingerprint` from `JobStock`, including memoized hits. The rows include normalization, cache management and other overhead, so the components do not add up to the entire preview.

| Job | Paths | Preview | Operation plans | Stock commits | Material hash | Cutting hash |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 22 | 13.083 | 10.165 | 2.457 | 0.234 | 0.003 |
| Mold | 10 | 44.425 | 37.987 | 5.859 | 0.158 | 0.004 |
| Manifold | 29 | 88.847 | 74.932 | 12.231 | 0.876 | 0.016 |
| Bearing block | 12 | 104.859 | 87.221 | 16.920 | 0.345 | 0.009 |

On Manifold the same planner then took each edit independently from the cold job. With top facing `stepover_mm = 10`, the preview took 8.168 s. Two operations replanned, facing and a wall finish. The ten reuse checks took 0.919 s in total. Nine were certified with the stock key and verified history. The other failed and the wall was replanned. Stock commits cost 4.622 s, material fingerprint calls 0.827 s and cutting fingerprint calls 0.017 s.

With top roughing `stepover_mm = 1.5`, the preview took 68.296 s. It replanned that operation and nine later ones, with 54.426 s in plan calls, 10.491 s in commits and 1.636 s in reuse checks. Both spots and both drills held by their recorded answers. The most expensive downstream replan was the 22.019 s top rest operation ending in `48e78a83a51f494d`. Its adaptive stages included 6.042 s in sections and 9.424 s in links and audit. The number of downstream paths whose geometry actually changed remains unknown. Earlier server jobs ran under different conditions, so a direct speedup comparison would be misleading.

### Bracket wall-face edit

For [#212](https://github.com/gardnervickers/chipwise/issues/212), operation 13 is `top-wall_finish-7bb61e3b73327b70`. The current suggested job has 22 operations on the top setup. A second preview on the same planner used `Operation::set_targets` to pick faces 4 and 8 from the original 4, 8, 22 and 25. A run at `601afca1` with diagnostic logging took 13.933 s cold and 6.249 s for the pick. Twenty paths were reused, including all twelve earlier paths. The selected wall took 4.481 s and the outside profile took 736 ms. Eight reuse checks totaled 206 ms, stock commits took 628 ms and no timed boundary mesh build appeared. A run before the strict height comparison gave the same reuse decisions in 5.981 s.

The outside profile exceeded the 16 MiB evidence budget after recording 78,779 checks. Of those, 67,884 region probes consumed 15.2 MB. A box now stores six coordinates and a verdict of clear or unknown carries no witness or lazy hash. The two verdicts remain distinct. A material hit still verifies the entire witness including float bits. The budget is unchanged.

With compact probes the same Bracket edit took 5.836 s after a 12.955 s cold preview. **Only the selected wall replanned.** The outside profile checked in 522 ms versus 681 ms to plan it cold. The edit spent 4.407 s on the selected wall, 706 ms in all nine reuse checks and 570 ms on stock commits. A boundary mesh was built during the cold plan and none during the edit. This demonstrates reuse on this workload. The load differed between runs, so the elapsed-time difference alone is weak evidence of a speedup. The flip coupon separately covers changed stock across two setups.

### Speed plan

None of the three #76 targets (5, 20 and 20 s) is demonstrated by the two-worker runs. Manifold also misses the first 60 s milestone. Profile the same input and resolution in an optimized build before extrapolating to the application.

1. **Manifold and bearing block.** Profile link search and its proof separately. The first Manifold roughing operation spent 16.463 of 22.100 s in links and audit. Its long rest operation spent another 9.472 of 23.045 s there. On the bearing block the first roughing spent 32.278 of 38.563 s there. Count repeated trial commits and identical clearance queries within the same snapshot first. The bearing block’s rotary finish alone took 34.735 s to plan.
2. **Mold.** The steep/shallow finish cost 22.207 s plus a 3.880 s stock commit. Profile contact certification separately from sampling. Keep exact boundary tests on near-contact moves. An approximation that changes a clearance decision cannot replace these checks.
3. **Bracket.** Top roughing took 4.518 s, including 1.916 s for links and audit. Floor rest took 1.625 s, including 526 ms in sections and 438 ms in level work. The empty-level paths described above remain worth keeping, but this run did not meet the subsecond rest goal. Instrument section lattice visits versus region construction for the remaining rest levels. A different digest alone can save at most the observed 238 ms of fingerprint calls on this run.
