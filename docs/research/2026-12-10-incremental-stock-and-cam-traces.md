# Incremental stock views and CAM traces

[Stock views, #279](https://github.com/gardnervickers/chipwise/issues/279) and [CAM stage traces, #280](https://github.com/gardnervickers/chipwise/issues/280) meet at a plan's recorded stock reads. A path can be reused when its inputs and answers still hold. Its cut must still be applied to the actual incoming stock.

## Correctness contract

A successful dense or sparse commit produces an immutable successor on the same lattice. For a particular snapshot and query, an inherited tile must produce the same bits as rebuilding that tile from its rays. A tile's dependencies include *every* ray that can change the answer, even when its own axial ray is unchanged. A material fingerprint includes the grid metadata, blank flags, empty flag and ordered digests of the canonical ray chunks.

Readers may query an ancestor, descendants, and siblings concurrently. A successor shares a lazy slot only if its entire input set is unchanged. Either snapshot may populate the slot first. An unavailable dependency proof, unsupported frame or exhausted cache falls back to the original computation. Failed commits publish no successor. Performance measurements and savings from a cache hit have no bearing on correctness.

A stage trace pairs keyed inputs with a result and a verifier for any additional reads. Reuse assumes the stage is deterministic on those inputs and that its input objects are immutable for the call. A hidden mutable input makes the stage ineligible for reuse until it has an identity or recorded read. A cached error needs the same proof as a success. Cancellation belongs to the current caller.

## Stock dependencies

| View | Dependencies and reuse boundary |
| --- | --- |
| Material fingerprint | Differences in immutable ray pages invalidate the containing 4,096-ray leaf. The root reduces all leaf digests in the original axis and chunk order. History and timing remain outside the material hash. |
| Cartesian columns | A 16 × 16 tile depends on its axial rays and the two full-depth stripes of perpendicular rays. Uncut cross-ray witnesses can prove a Boolean answer for every position in a transverse cell. Ambiguous sub-cell and plane-contact queries take the existing exact path. |
| Empty level or clip | Per-tile reachable cell extents and a whole-projection extent can prove a requested level empty. A cold clipped query bounds the work it spends establishing that proof. |
| Plane bitmap and contours | A chart includes its frame, domain, lattice phase, dimensions and query kind. A 32 × 32 tile covers the projected rays through its sample positions. An above-plane query reads the full column. Edge refinement, connectivity and contour emission retain their original order. |
| Native boundary mesh | Each patch spans consecutive padded Z cell layers. A changed sample affects both adjoining layers. Patches join in the original first-encounter order for vertices and triangles. Rectangular, compressed and coarse boundaries keep their own selection rules. |
| Local path reuse | A recorded local question identifies a conservative set of immutable ray pages and any additional state it reads. Identical page allocations on the same grid prove the local material unchanged, including across sibling branches. Expired or incomplete evidence takes the answer verifier. Whole-stock and cutting-history reads require their own evidence. |

One scalar top per native ray cannot answer all above-plane queries. Two coordinates inside one transverse cell can encounter different perpendicular-ray endpoints. Plane contact also distinguishes a thin surviving skin from material that ends exactly on the plane. The witness and fallback preserve both distinctions.

## Stage boundaries

Stock commits retain time and collision attribution. A feed edit can preserve every material interval and still change a subsequent commit record or a historical occupancy answer. Exact commit reuse therefore includes the timed path chain, assemblies and sweep options.

Resolved setups depend on incoming stock and workholding. Planning distinguishes exact input hits from stock reads that can be verified after an edit. Lowering carries machine and tool state between operations. Posting incorporates the dialect, options, names, work offsets and headers. The decoder consumes actual posted text and line mappings. A geometric replay checkpoint restores intermediate ray work at an operation boundary. The current run supplies motion attribution, clocks and the canonical volume and collision reductions. Findings and presentation rows can also depend on authorization, ownership, labels or surrounding operations.

Cache capacity, eviction order, and whether an independently correct calculation runs in parallel affect throughput and memory. Missing a reusable tile or prefix costs compute. Reusing one on incomplete evidence changes a machining result. Coupon tests exercise dense and sparse cuts, no-ops, retained branches, query boundaries, edits and cold-versus-warm output.

## Local measurements

The following Mac coupon timings use the same inputs in each pair. These measurements ran alongside other builds, so they characterize the individual workloads and their variability.

| Workload | Fresh or baseline | Incremental |
| --- | ---: | ---: |
| Fingerprint evaluation over 12 branched commits, four Rayon threads | 10.96 ms | 4.36 ms, 80 of 108 leaf digests shared |
| 442,368 Cartesian section questions across 12 cuts | 19.79 ms | 17.49 ms, 373,506 positive answers in both runs |
| Eight localized cuts and native boundary meshes | 55.45 ms | 31.43 ms |
| Six cuts with bitmap, plane and above-plane queries | 65.37 ms | 35.67 ms |
| Late edit in a 288-move six-operation replay, four Rayon threads | 4.87 ms | 2.18 ms |

Capturing the six-operation replay's first checkpoints cost 5.68 ms against 5.12 ms fresh. In the mesh workload the cuts themselves rose from 3.12 ms to 3.85 ms. Reusing previously sampled layers accounted for the overall reduction. On the section workload the six commits rose from 1.85 ms to 2.08 ms.

The default Bracket job produced 22 planned operations and 22 toolpaths in all runs. Against base `e6173ea2`, five alternating fresh-process pairs with four Rayon threads and Cargo's `quick` profile gave cold medians of 11.17 s (5.97–11.44 s) and 6.43 s (5.37–10.35 s). Unchanged warm medians were 55.45 and 59.46 ms. On two runs per version, whole-process CPU time for STEP analysis, the cold plan and its warm repeat averaged 16.99 and 14.49 CPU-seconds. Concurrent Mac load varied. This comparison used the 10:43 local stock/plan snapshot, before later downstream posting changes. The Bracket job exercised no boundary mesh builds. The final candidate also passed the repository’s enforced Bracket budget on all three cold runs (4.366, 4.319 and 4.199 s).

On the flip coupon an unchanged warm plan reused 15 operation paths and six stock commits. Cold planning took 576 ms and warm repeats took 8.7–9.2 ms. On a facing and roughing job, changing the second operation's stepdown to 0.8 mm reused the first operation's lowering and replay checkpoint. The posted program, decoded motions and clearance were checked against the edited inputs.

On the final candidate, the public pocket job ran with the default stock pitch and the generic mill/LinuxCNC post. Five paired runs per worker count compared full NC, replay findings, wire playback, and stock-volume bytes. The late edit reused the first operation's lowering and stock checkpoint.

| Default-pitch pocket replay, median | Baseline fresh | Baseline traced cold | Baseline warm | Edited fresh | Edited warm |
| --- | ---: | ---: | ---: | ---: | ---: |
| One Rayon worker | 1,364 ms | 1,368 ms | 432 ms | 1,420 ms | 473 ms |
| Four Rayon workers | 423 ms | 417 ms | 164 ms | 435 ms | 182 ms |

With four workers, unchanged face review fell from 237.48 to 2.79 ms and unchanged posting fell from 14.84 to 1.02 ms. The late roughing edit changed machine time and NC while preserving the face review inputs. Face review then fell from 226.67 to 2.95 ms, posting fell from 22.53 to 11.17 ms, and the post verified 29 reusable blocks. Reopening the edited job in a fresh engine took 426 ms.

Rendering 2,000 base operation rows took 31–38 ms fresh and 22 ms warm. A 4 × 4 mm coupon with 2 mm excess and 0.25 mm pitch took 31–43 ms for 50 fresh stock-face judgements and 1.35–1.41 ms warm, including input verification.

A separate checked-post benchmark changed the final operation's 128 feeds and last endpoint out of four operations and 512 moves. Across 30 paired runs, the XYZ median fell from 1.625 to 0.654 ms and the indexed XYZA median fell from 2.102 to 1.091 ms. The cold traced medians were 1.653 and 2.095 ms. Both edited jobs verified 384 reusable formatted blocks. Feed limiting, line attribution, independent program readback and time estimation ran on each reassembled program.

## Compatibility and ownership

The upstream stock-on-face area accumulates identical projected cell areas in a parallel floating-point reduction. On a non-dyadic grid we observed 1–3 ULP differences between two fresh runs. Each qualifying stretch on an axis has the same projected area. The candidate counts those stretches per axis, multiplies each count by its projected cell area once, and reports the largest projection. Rays, qualifying stretches, deepest witnesses and threshold policy keep their original definitions. This selects one reproducible floating-point area for new reviews, which can differ in the last bits from a previously saved finding. The inclusive reporting cutoff is `max(1 mm², 4 × resolution²)`. When an old area lay within rounding distance of the cutoff, the warning can change. On a 70-ray slab with a 0.04 mm skin, count times projected cell area gives 0.9999999999999998 mm². The upstream sum gave 1.0 mm² with one and two workers, and 0.9999999999999997 mm² with four. The public verifier reported the face in the first two runs and omitted it in the third. The deterministic verifier omitted it at all tested worker counts. Unequal-pitch coupons cover just below, exactly at and just above both the 1.0 and 1.5625 mm² cutoffs on one, two and four workers.

On the default-pitch pocket, warm and fresh executions, including a new STEP import, saved job and new engine, produced identical NC, motion, playback, volume and findings on one and four workers. Separate enabled and disabled processes matched across all 18 composite outputs and six ordered lists of per-face areas and witnesses. The SHA-256 digests after the deterministic change are `578b1ec4ee888c765d8e8609a4d29a505a3ee4e25d5e7a3cb15ad0854025029d` for baseline and `e11c48eb73b33bece147c3898524f81ab0bbb07dec1abc9307612c3841ec9d95` for the edit.

StockView callers keep the same query surface. Unsupported query frames, rotary replay transitions and planner inputs without a complete dependency contract take the established calculation path. The operation owner still applies a reused path to the stock for the current revision. Per-ray cutting-history redesign and parallel planning of disjoint operations are separate work.

Registered planners can opt into reuse by declaring their configuration identity and dependency scope. The default registration recomputes them. Stock read evidence includes captured inputs, nested trial commits and distance-source answers. A read record over 16 MiB loses cross-stock reuse. Oversized or unrepresentable inputs still execute on the caller's stock. Public replay hosts construct their trace stores with `ReplayMemo::default()`.

The mesh patch budget is per blank lineage. Chart retention is bounded per snapshot, so total chart memory depends on how many snapshots callers retain. The native sampler and verifier handle workloads outside these retention limits.

## Reproducing the checks

Run from this checkout inside the project flake. The first command compares derived view state across retained branches and fresh rebuilds. The next two exercise public posting, replay and playback with a warm store and with cross-revision trace reuse disabled. The process-wide switch is sampled when a store is constructed. The final command is the repository's reviewer suite.

```sh
nix develop -c cargo nextest run --cargo-profile quick -p chipwise-dexel -E 'test(stock::planning)'
nix develop -c cargo nextest run --cargo-profile quick -p chipwise --test replay_traces
nix develop -c env CHIPWISE_DISABLE_TRACE_REUSE=1 cargo nextest run --cargo-profile quick -p chipwise --test replay_traces
nix develop -c scripts/check.sh
```
