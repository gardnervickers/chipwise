# What can we prove about stock between passes?

Study of Chipwise `6257ec71a` and [CAMlib `aaf4a6cab`](https://github.com/stevecad/camlib/tree/aaf4a6cabe8cd6cae5b4b6370a66211f8659c5bd) on 29 December 2026. This is an engineering experiment. The application keeps its current simulation, planning and release behavior.

**Recommendation.** Keep Chipwise's current stock and playback history. Borrow the distinction between known air, known material and unresolved space. Try proving the disputed region from the existing cuts before spending memory on a finer global grid. Keep CAMlib as an independent reference for the inputs both kernels can represent.

## The operator's question

The last two passes overlap on the screen. Did the cutter leave a ridge between them? An extra stripe in a rendering, a zero count of occupied samples and a planner's claim to have visited both rows can all give the wrong answer. In an [earlier example](../local-refinement/README.md) a 0.2 mm grid missed a real 0.03 mm web. Replaying at finer pitch made it visible. On other parts the programmed path itself stops short. A stock method has to preserve that distinction.

Ask about a finite region in part coordinates at a specific point in the job. For a wall, use a narrow strip outside the target surface and beyond the allowed stock. Include only motion already executed. Each query has three possible outcomes.

* **Clear.** The whole strip is outside the blank or covered by removal that can be established from those cuts.
* **Material.** There is evidence for material in the strip. Keep a witness, and distinguish contact at a boundary from positive volume.
* **Unresolved.** The spatial resolution, motion description or work budget cannot settle the question. Keep that uncertainty visible even if the displayed centre sample is empty.

An allowance, a protected tab, a cutter that cannot fit and an omitted move have different implications even if their final stock looks identical. Interpretation belongs to the owner of the machining objective. Visibility of a stock overlay is a presentation choice.

## What transfers from CAMlib

The distinction between **a sample on a ray** and **a statement about the entire prism around it** matters more than the number of rays.

| Mechanism | CAMlib | Where it fits in Chipwise |
| --- | --- | --- |
| Certain and possible material | [Each prism](https://github.com/stevecad/camlib/blob/aaf4a6cabe8cd6cae5b4b6370a66211f8659c5bd/src/dexel.rs#L1-L26) carries two interval lists. Every cross section in a certain interval is full. Outside the possible intervals the cross section is empty. | [Chipwise's native rays](../../../crates/chipwise-sim/README.md#spacing-and-geometric-error) carry continuous endpoints on a line. Carry the certainty of a query separately from its centre sample, as [cell support](../../../crates/chipwise-stockview/src/measure/cells.rs) already does. Copying a line interval into both lists would invent certainty. |
| Coverage from several cuts | [The height field](https://github.com/stevecad/camlib/blob/aaf4a6cabe8cd6cae5b4b6370a66211f8659c5bd/src/stock.rs#L2949-L3049) subdivides a footprint and requires every piece to fit a contributing pass. A corner or centre can rule out a candidate. Those points alone cannot prove coverage. | [The native cutting index](../../../crates/chipwise-dexel/src/stock/planning/engagement.rs) can already certify a hull covered by one eligible sweep. [Finishing](../../../crates/chipwise-stockview/src/clearance/sweep/columns.rs) can also split a particular cutter-frame request. Reuse that principle for a spatial query without assuming a single upward direction. |
| Evidence across setups | [Indexed setup knowledge](https://github.com/stevecad/camlib/blob/aaf4a6cabe8cd6cae5b4b6370a66211f8659c5bd/src/dexel/setup.rs#L1-L29) keeps extra evidence from passes in a compatible frame alongside grid intervals. | Use the actual part-frame prefix and its transforms. A new setup can inherit the same material. Mutually exclusive branches, a replaced blank, a redraw at a different clock and incompatible remounts need distinct treatment. |
| Direct Rust use | [Preview and apply](https://github.com/stevecad/camlib/blob/aaf4a6cabe8cd6cae5b4b6370a66211f8659c5bd/src/dexel.rs#L610-L637) allow an external caller to replay motion through the original engine. | Keep this as an independent comparator on supported inputs. A second live planner would require a second account of the initial solid, tools, axis law, rounding, cuts, remounts, and invalidation. |

### The update rule

Start with two sets enclosing the true modeled stock, `certain ⊆ stock ⊆ possible`. For one move, independently enclose what its cutting portions remove, `inner ⊆ sweep ⊆ outer`. Apply both updates at the same instant.

```
certain'  = certain  minus outer
possible' = possible minus inner
```

Every point that might have been cut loses its guarantee of being present. Only points guaranteed cut lose their possibility of being present. For several independent *enclosures of the same stock*, the union of certain regions and the intersection of possible regions are still sound. For a numerical volume interval, take the strongest lower and upper bounds across grids. Never sum overlapping grids. An empty region can be established by covering different pieces with different proofs. A gap in a proof alone cannot establish a physical ridge.

In particular, subtracting the union of inner sweeps from the initial enclosure can prove **air**. Labelling all the remaining space **material** would require the other half of the argument, including the initial solid and every relevant outer sweep. A tool omitted from a removal index may weaken an air proof. Omitting that same tool from a material proof could make it wrong.

## What held up on the workstation

### Can a coarse grid distinguish a real web from a missed sample?

We ran CAMlib unmodified through a [separate Rust consumer](probe.rs). In an 8 × 6 × 3 mm box, a flat 4 mm tool swept from X−3 to X11 and back at Z1.25. It spans the full length. The first row at Y0.8 cuts through Y2.8. At Y4.7 the second overlaps by 0.1 mm. At Y4.9 it leaves a web of the same width. Exact remaining volumes are 60 and 61.4 mm³ respectively. These simple solids let us check the whole volume of each ray prism independently.

| At 0.5 mm pitch | Height field at seam | X and Z prisms at sample | Y prism at sample |
| --- | --- | --- | --- |
| 0.1 mm overlap, one operation | Clear in all 16 seam cells | Unresolved | Clear |
| Same cuts, separate operations | Unresolved | Unresolved | Clear |
| 0.001 mm overlap | Unresolved | Unresolved | Clear |
| 0.1 mm web | Unresolved | Unresolved | Material |

The Y ray runs across the web and retains the actual interval. It guaranteed material over Y2.80002–2.89998 mm. The X and Z grids could not settle that point. Voting on these three answers would discard the only decisive observation. Conversely, the Y grid's whole-box volume interval for the overlap was 48–72 mm³, much wider than Z's 59.99952–67.00044 mm³. The best direction depends on the question.

At 0.25 mm with shifted seams, the web and overlap classifications agreed with the coarse run. Across the six coupons and eight indexed stock states below, no prism guaranteed false material or excluded true material beyond the 10⁻⁸ mm³ comparison tolerance per grid. This test checks positive volume. It cannot bound errors confined to a surface.

### Can an independent model explain two air passes?

The [continuous quality benchmark](../../benchmarks.md#posted-toolpath-quality) initially found two whole cutting moves with no sampled engagement on the indexed Bracket. This study and its reproduction use that pre-trimming program. The reviewed benchmark baseline now uses the facing planner that removes those rows. We replayed the [original posted rows](bracket.json) in CAMlib. Both operations use the same nominal flat Ø25 mm cutter envelope with 4 mm cutting length. The blank measures 120 × 80.8 × 25.8 mm. A0 faces at model Z25. A90 cuts to model Y40. We inverted the +X table rotation about the G54 pivot (0, 0, 20) and restored the origin at model Z25. The saved input includes program lines, endpoints in both frames and original job and NC hashes.

Placement matters even when the times agree. The blank spans Y−40 to Y40.8. Centering on stock moves the datum to Y0.4. With the same relative floor this put the A90 pass at model Y40.4 in a first attempt to reproduce the saved job. The two air lengths still agreed. Restoring the [part-centred origin and post options](../../../cam/acceptance/quality/bracket-indexed.job.json) reproduced all twelve traversals in the **part frame** and the exact archived NC bytes (SHA-256 `ae5da57412164f744fefa54014b7a1a861439a5c9d6a4c5f26c292979f473958`). The last rows at lines 38 and 64 together account for 291.6 mm and 29.18 seconds of modeled cutting motion.

| After both faces | Exact remaining mm³ | CAMlib lower–upper mm³ | Rays changed by the final row on each face |
| --- | ---: | ---: | ---: |
| 0.50 mm pitch | 240,000 | 239,407.31164–240,903.80007 | 0 and 0 |
| 0.25 mm pitch | 240,000 | 239,407.31164–240,155.65162 | 0 and 0 |

Replaying seven rows instead of eight at A0 and three instead of four at A90 gave the same per-grid volume bounds and interval counts at each pitch. Independently intersecting the ordered full-width strips with the incoming rectangles confirms zero new width on the last row of both faces. Dropping the preceding row as well loses coverage. This independent check matters because unchanged bounds alone can hide a small cut. This is a geometric experiment with facing strokes only. It excludes links, entry, indexing motion and machine behavior. A deliberate spring pass may also cut no new nominal material.

The post-index interval still spans 748 mm³ at 0.25 mm. That uncertainty can coexist with a decisive answer at one location. Whole-job volume alone would be a poor way to explain a stripe to an operator.

### What can the existing Chipwise history prove?

The [native trial](../stock-union/README.md) kept the cutting inset and changed only how the caller asks for coverage. One sweep proved one of 63 boxes empty. Partitioning along part axes proved 14. Following the stroke direction proved 20, all those with sufficient supporting geometry, at a 2,048-unit limit. All 18 real webs remained unresolved. Corners and centre would have falsely cleared 11 of them. The 25 other nominally empty boxes lacked the overlap or lateral cutting evidence required by this proof.

We then tried two different tool axes. A top cut reaches through Y0.2. A side cut starting at Y0.1 clears the rest of the box. Starting at Y0.3 leaves 0.1 mm of material. The same corners and centre are clear in both cases. The whole-region test proved only the first case clear. In separate challenges the latest stroke was unrelated or too short for the enlarged enclosure. Both defeated the direction heuristic without producing a false clearance.

We also asked about the [real Bracket faces before cutting](../stock-union/README.md#posted-bracket-facing-rows). Starting 0.011 mm above the programmed floor, one predecessor covered each last row's in-stock footprint. Subdivision proved the **entire face interior** clear in 111 calls at A0 and 23 at A90. One hull could do neither. Moving the lower limit to 0.010 mm reached the trial's cutting inset and numerical guard. The complete footprint down to the actual floor stayed unresolved. The penultimate rows stayed unresolved even on the interior, then removed about 980 and 680 mm³ of modeled stock. This distinguishes three useful facts about a final row.

- Replay detected no new removal.
- Its nominal full-width flat sweep added no coverage in this blank.
- Its inset history could establish air over most of the thickness. It could not rule out material all the way to the floor.

Only the second statement relies on the special geometry of these facing strokes. Never treat the first as permission to delete motion. Measuring the third before the move avoids using the candidate's own removal to justify skipping it.

The median time per query in the synthetic batches rose from 0.166 µs for one hull to 14.56 µs for the directed search. This is a reason to start at ambiguous regions. A global second representation has a different cost. CAMlib's measured inline ray size was 48 bytes. For this blank, [rounding dimensions up](https://github.com/stevecad/camlib/blob/aaf4a6cabe8cd6cae5b4b6370a66211f8659c5bd/src/dexel.rs#L116-L125) gives 239,136 rays at 0.25 mm and 5,950,656 at 0.05 mm. The inline arrays alone would occupy about 11 and 272 MiB, before interval spill, views and history. These are storage estimates for that representation. Measuring incremental memory in Chipwise would require an integration.

## The next integration experiment

Keep the measurement separate from the decision it informs. The same geometric fact can help an operator inspect an apparent ridge, explain an uncertain entry or diagnose an empty cutting move. These uses need different motion prefixes and different evidence.

1. **Choose the exact question.** For a floor, use a local slab above the requested level plus allowance. For a wall, use a strip framed by its outward normal, bounded by the intended face and depth interval. Exclude other walls across an opening. Include surface approximation error in the comparison. Stock in a hole or outside a selected region need not be a machining error.
2. **Start with existing evidence.** For planning, use the immutable incoming snapshot. For the playhead use [that playback's clock](../../kernel.md#local-stock-inspection), including only the executed fraction of the active move. A claim about the delivered part requires decoded posted motion, which can have different segments and axes. An air-cut investigation must inspect the stock immediately *before* the candidate stroke, including the right order within that stroke. Inspecting after it cut away the evidence would make even productive passes look empty.
3. **Refine a disputed region on demand.** First try cheap enclosure or single-sweep tests. A miss can lead to bounded subdivision. Use the original snapshot for all subqueries. Honor the caller's cancellation and total work limit across all retries. Keep the physical region in part coordinates even if the search uses a convenient local basis. Enclose the entire requested volume under floating-point rounding. Record what was unresolved.
4. **Preserve the ownership boundary.** The dexel layer knows the actual committed sweeps and their errors. The [stock provider](../../../crates/chipwise-stockview/src/lib.rs) can report a stronger answer through the existing cell support hook. Keep the provider independent of toolpath names and UI tolerances. A complete certificate may prove an empty cell. A partial result needs conservative volume limits and the appropriate unknown fields. A host should never have to reconstruct a cutter from a drawing or infer air from a transparent pixel.
5. **Challenge an edit.** Replay the same position after modifying one earlier path, undo, then compare to fresh runs. Include a fixture-limited wall, a narrow ridge that no centre ray hits, a deliberately retained tab, a stock transfer, and a move whose rounded endpoint crosses the tolerance. Prove that any reused result is bound to the material, ordered motion prefix, tools, transforms, error model and query. Equal display meshes alone do not permit reuse.

Start with inspection only. Report the fraction settled, wrong decisions, unresolved reasons, p50 and p95 latency, extra retained bytes and cancellation delay. Stop if refinement erases a known web, treats an unsupported motion as empty, or cannot improve on local replay at a practical cost. Changing the default replay representation would additionally require measured wins on complete jobs, partial playback and remounts, under both a cold start and editing pressure. Stock estimates in a quality report do not change release policy.

## Reproduce the independent reference

The [consumer manifest](probe.toml) is separate from the Chipwise workspace. The normal benchmark never fetches or links CAMlib. To replay the study, use the following commands from the project root. They require the [workstation runner](../../integration.md#run-from-the-mac) with the dependency sources available to Cargo offline. The archive digest pins the exact export used in the study. If a regenerated archive differs, verify its contents before comparing results.

```bash
(
  set -eu
  rev=aaf4a6cabe8cd6cae5b4b6370a66211f8659c5bd
  archive=$(mktemp CAMlib-stock.XXXXXXXX)
  trap 'rm -f -- "$archive"' EXIT
  robo-gh api --method GET "repos/stevecad/camlib/tarball/$rev" > "$archive"
  python3 scripts/workstation.py --add "$archive" -- bash -eu -c '
    data="$PWD/docs/research/stock-bounds"
    source="$PWD/$1"
    echo "1e7b6940d3e283525760086ce660983a78f9d91c8671205087ac5671d1b455ee  $source" | sha256sum -c -
    cd "$(mktemp -d "$TMPDIR/stock-reference.XXXXXXXX")"
    mkdir camlib src
    tar -xzf "$source" --strip-components=1 -C camlib
    cp camlib/Cargo.lock Cargo.lock
    cp "$data/probe.toml" Cargo.toml
    cp "$data/probe.rs" src/main.rs
    CARGO_INCREMENTAL=0 cargo run --offline --profile ci -- "$data/bracket.json"
  ' stock-reference "$archive"
)
```

Before these files are tracked, add a separate `--add docs/research/stock-bounds/…` argument for each of `probe.rs`, `probe.toml` and `bracket.json`. The output includes the per-grid bounds and oracle errors. Timings exclude preparation and the oracle. A second NixOS process with the same pinned source reproduced all six coupon cases and all eight indexed states exactly apart from wall timings. The [Chipwise probe](../stock-union/README.md#reproduction) has no external dependency.
