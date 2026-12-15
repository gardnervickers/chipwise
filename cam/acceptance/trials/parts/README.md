# Blind 3-axis trials

![Four machined shapes](overview.png)

Each packet starts with one STEP and its matching [brief](briefs/).
The dimensions describe the model, independent of the work offset.
Stock and fixtures are simulated assumptions. No physical machine run.

| Part | Main question | Evidence to inspect |
| --- | --- | --- |
| [Guide comb](briefs/guide-comb.md) | Can a user choose different entry styles without losing floor coverage? | Follow the first engaged move at each open end and at the closed keyway. Check the last floor stroke and tools actually used. |
| [Bearing carrier](briefs/bearing-carrier.md) | Can a user edit two blind holes among eight Ø6 holes without disturbing the flip? | Check the physical side of each seat, full-diameter through exits, flat bottoms and second datum. |
| [Return plate](briefs/return-plate.md) | Can the user finish one connected channel and keep independent axial limits? | Count lifts, entries and reversals at the three bends. Compare the two roughing paths and inspect the last floor sweep. |
| [Forming die](briefs/forming-die.md) | Can one bowl be refinished independently? | Compare both rims, steepest slopes, pad, final land coverage, spacing and time before and after. |

## Give the persona this instruction

Use only the workbench and the provided files. Work like a machinist trying
a new CAM application. Scan for the next relevant control, try the natural
pick first and use hover help when unfamiliar. Don't read every panel up
front. No source, API, DOM inspection or outside assistance. If you hit
the same dead end twice, record what you expected and move on. Start with
a blank job. Save the first proposal before making further changes. Keep
a second saved job after the change. Supply replay screenshots, operation
order, estimated times and any omitted or questionable cuts. Give separate
verdicts on ease of programming and whether the motion meets your expectations
of a professional CAM suite. Name any concrete reason you would redo a cut.

## Reviewer only

Give a fresh persona the paragraph above, one brief and its STEP. Keep the
[amendments](amendments.md) private until the checkpoint. Allow 20 minutes
of active interaction before the change and 8 after. Track computation waits
separately. Record time to first useful path, wrong picks, repeated actions,
confusing terms, work lost during edits and time to recover. A blocker before
the first save is itself a result. Stop repeating a trial if a second run
adds no distinct finding. Change the task or investigate the blocker.

Check emitted moves and replay independently of the persona's verdict.
A named operation or a planned depth alone is insufficient. Record separately
whether the initial job and edit meet the brief, any workaround needed, and
whether the persona found the task efficient. Keep evidence of the first
missing, misplaced or unnecessarily repeated stroke. Use the saved jobs to
reopen both versions for human review.

### Independent checks

- **Comb** — Finished depths relative to top are 11, 11, 8 from left
  to right at the front, 11 at the rear, 6 at the right opening and 5 in
  the angled slot. The keyway's final skim should start with 0.15 mm of
  material. Check the two-tool limit including the face cut.
- **Carrier** — In original model coordinates the blind floors move from
  Z8 to Z10. Their mouths are at Z17. The six mounting holes still pass
  through. Four top counterbore shoulders are at Z16, the two rear ones at
  Z5, the bearing seats at Z15. The underside key center at (26,61)
  distinguishes a true flip from a mirrored program.
- **Return plate** — Lane centers are at Y17, 35, 53 and 71. The final
  channel floor is Z7 in model coordinates. The revised wall tip should
  stop at Z7.25. The rough floor is nominally Z7.20. Check for residual
  strips even if both operations report success. Each port starts 7 mm
  above the underside.
- **Die** — Original model Z minima are 7 and 11, tray Z19 and pad hole
  bottom Z12. For ball radius R and cusp h, flat-surface spacing is
  2√(2Rh − h²), about 0.4895 and 0.3463 mm for the original and revised
  targets. This is a sanity check only. Inspect surface-normal residuals
  on the slopes before claiming either limit. The shallower bowl is the
  unchanged control.

Rebuild with `uv run --with build123d==0.13.0 generate.py` in this directory.
The generator checks one valid solid and volume after STEP round trip.
The preview illustrates the parts as generated on 2026-12-15.
