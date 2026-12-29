# Prepared ball finishing

## Scallop height for Parallel and Waterline

Open **Passes → Scallop height** and enter a target in millimetres, such as 0.005 or 0.010. Use a ball-nose cutter at a fixed tool axis, including a locked rotary index. With a target set, **Maximum stepover** caps the row pitch for Parallel. **Maximum stepdown** caps the vertical spacing for Waterline, and **Max flat stepover** caps its rows on detected flats. Clear the field to return to fixed spacing. The native saved override is `scallop_height_mm`. Surface finish Ra continues to set its existing cutting-data limits.

The plan uses a tighter contact and linking tolerance for this operation and estimates the height between neighboring passes on its drive mesh. The Passes readout reports the largest **sampled interior** crest and how many attempted transects enclosed an interior ridge. It flags an interior sample above the target and reports edge differences and unmeasured samples separately. Inspect omitted cuts, edges and surface form as well. STEP tessellation, posted motion, machine settings, tool deflection and incoming stock can affect the finished part. Stock verification and posting still follow the job's usual requirements.

## STEP mesh precision

The **Model** panel shows the nominal deflection of the imported mesh. Enter a **Mesh deflection limit** from 0.0001 to 0.04 mm and choose **Compare resolution** to review a new tessellation of the same STEP. **Use this resolution** opens a replanned job at the selected precision. Undo can return to the previous model. Clear the limit and compare again to restore the default. Finer imports can take longer and affect earlier operations, including those using stock or fixtures selected from the STEP.

The saved job records the selected limit. The workbench and CLI use it when reopening. Rust callers can load the matching geometry with `Part::from_step_for_job`. Nominal deflection is the tessellator's input ceiling. Inspect the machined form against the design when the tolerance matters.

## Custom prepared paths

The [public API test](../crates/chipwise/tests/ball_finish.rs) plans an original raster and alternative walks, checks sampled coverage on a known inclined plane, and releases a freshly confirmed result through the ordinary engine. The APIs are opt-in. They do not change built-in parallel finishing.

## Define one operation

Keep one immutable document, one setup, the imported part and a named final parallel finish after its preparation. The comparison requires complete, clean, posted replays with recorded stock. Fix the external inputs across engines too. These include the selected face, clipped region, cutter, rim cuts, pass geometry, sampling, permitted directions, spindle field, entry policy, measurement method and acceptance thresholds. A matching document alone cannot establish those external choices.

Keep the surface objective independent of rotary availability. A fixed orientation or index uses the operation's own axis. For simultaneous work provide a deterministic tip-XY field in the part frame. The registry declares simultaneous dispatch per operation kind. A field cannot override an authored index, and the declaration must be appropriate for every parallel finish in the job. Use the same clearance, coverage and residual requirements whichever joints move.

## Construct contact paths

Use [strategy::boundary](../crates/chipwise/src/strategy/boundary.rs) with simple polygonal rims, in millimeters in the part XY plane. Supply a regular upward-facing STEP height patch. The caller owns the polygonal representation and allowed cutter footprint. Circular edges require an explicit approximation.

* Choose bidirectional rows only when permitted. `zigzag` optionally blends adjacent rows inside the filled region. `zigzag_compact` additionally requires an explicit contact-plane displacement limit. The first and last turn chords stay fixed. A narrow component may rely entirely on its rim cut.
* `join_rims` retains the original order and direction of open passes. Include only rims already requested for cutting. `connect` and `connect_from` require permission both to reverse passes and to repeat portions of rim cuts. They decline unsupported endpoint topology. The latter scores feasible open starts within the former's total recut budget. Constant finite scores minimize repeated chart length within that pairing family. Neither choice predicts entry clearance.
* Register [BallFinish](../crates/chipwise/src/strategy/boundary/operation.rs) on a private engine under `OpKind::ParallelFinish`. The pattern checks the part and sole target, uses the selected ball cutter and forms guides from the normal offset. The contact step limits XY sampling. A wrapper may call `plan_with_tip_step` to also limit projected guide XY chords. Height resolution, machine motion and linking remain shared.

Compare orders of the **same** contact paths. Changing pitch, turn geometry, sampling or permitted axes defines another experiment. A contact-plane shift is independent of job tolerance and the requested surface envelope.

## Price, measure and release

1. Use a fresh engine per attempt with `PlanControl::record_stock` enabled. Preserve the original result. Independently audit its posted replay, including cutting and non-cutting motion. Check penetration against all operations and coverage from the finish alone. An unknown or incomplete measurement cannot pass.
2. [PreparedFinish::capture](../crates/chipwise/src/finishing.rs) records timing, executable identity, preparation prefix, stock evidence and physical conditions. Use `Assessment::Passed` only for an independently qualified replay. A clean shared verification does not establish a scallop target.
3. Capture speculative prices as `Unmeasured`. Keep lightweight records and discard speculative engines, plans and stock. `rank` accepts only comparable, strictly faster authorized proposals. Equal times retain input order. Keep distinct sources even if posting rounds them to the same executable.
4. Rebuild proposals in order, independently measure each rebuilt program and require `Proposal::confirms`. Only a passing match from a separate replay can replace the original. If none confirms, keep the original if qualified. Missing, failed or conflicting evidence never clears an ordinary hold.
5. Use the shared `Engine::post` with the same posting options. Check the setup, holds and `matches_output` before accepting the result. The preparation comparison includes exact preceding lines, so a changed header may invalidate it. Never promote a speculative stock snapshot.

The test's sampled bank check illustrates the caller boundary. It gives no guarantee between grid sites and no physical-machine acceptance. Use a measurement suited to the actual tool, machine interpolation, region and required uncertainty.
