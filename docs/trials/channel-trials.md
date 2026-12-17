# Blind CAM trials and channel replays

[Engineering handoff](../handoff.md) · [Kernel map](../kernel.md) · [Scripted feature trials](README.md)

A blind trial asks whether a machinist can discover and use a control. A saved job lets an engineer check the motion independently. Keep those two sources of evidence separate. The cases below were authored for Chipwise. Both are now known examples. Use fresh geometry for a new discovery claim.

## Design a trial

For efficiency complaints, capture the unaided first attempt before asking the persona to tune the cut. Have them review spindle speed, feed, radial engagement and depth of cut, adjust relevant values within the job constraints and simulate again. Compare time, motion and coverage for the same work. If the persona cannot tune the cut, record the obstacle and leave the efficiency verdict open.

1. Pick one question. Write down a measurable machining requirement, a plausible wrong interpretation, a second geometry where they differ and a stopping condition. An angled outlet distinguishes travel along a wall from distance beyond the blank. A perpendicular outlet alone cannot.
2. Give a fresh persona only the STEP, the initial brief and access to the rendered workbench. A browser driver can click, type, orbit, hover, capture screenshots and save downloads. Keep source, hidden state, network responses, reference jobs and the feature inventory out of view. Give no hints about control names or locations.
3. Ask the persona to behave like a busy machinist familiar with Fusion. Scan likely controls first. Discover unfamiliar terms through normal interaction. Record the first pick, false starts, mistaken expectations and recoveries. After a few unsuccessful attempts, record the blocker and continue with independent work.
4. Once the first choice is recorded, send a realistic revision. Before sharing any measurements, ask what each setting means and what the persona expects to see. Save the updated job, setup sheet, review-only program and a few views of the choices, warnings and simulation.
5. Have a separate reviewer check the saved intent and reconstruct the posted motion. Report unaided discovery, correct interpretation, successful editing, path quality and unresolved issues separately. A favorable rating or successful export alone cannot answer those questions.

If repeated attempts produce only the same obstacle, isolate it in a small regression. If the exercise stops producing useful evidence, change the geometry or question before another run. For a discovery retest use a fresh context. A concise handoff can include one screenshot per surprising result and the saved artifacts. Full action traces are useful when investigating a disputed interaction.

## Replay the saved jobs

Each directory contains a STEP and the corresponding saved workbench document. Keep each pair together. The jobs use a generic LinuxCNC mill, one top G54 setup, stock-top front-left zero, pre-sized 6061 box stock and T4, a 6 mm flat end mill. Both specify 0.3 mm wall and 0.2 mm floor allowances in roughing. The operator requested wall finishing before floor finishing. All dimensions below are millimetres.

From the repository root, after the [native build](../../README.md#local-step-cam), use a fresh output directory. Set `bin` to the binary under test if using a different build profile.

```sh
bin=target/release/chipwise-cam
out=$(mktemp -d)
for part in estuary switchback
do
  case_dir="docs/trials/fixtures/$part"
  "$bin" post "$case_dir/part.step" --job "$case_dir/job.chipwise.json" \
    --out "$out/$part.ngc" || exit 1
done
printf 'Review programs in %s\n' "$out"
```

Both replays at `56963863f` warned about vise grip, absolute travel checks requiring gauge length and measured carriage work offset, and unchecked controller-managed M6 travel. These are software review examples. No physical machining was performed.

### Estuary

[STEP](fixtures/estuary/part.step) · [Saved job](fixtures/estuary/job.chipwise.json) · 144 × 100 × 18

The south recess floor is at Z−7. The offset west–east channel floor is at Z−4.5. The stepped well with three islands was supplied finished and excluded from the brief. The starting box in replay still contains material there.

- Initial task: rough and finish the south recess. Continue each wall stroke straight for 5 mm past its selected end.
- Revision: finish the offset channel too. Its two separate walls must each reach 4 mm beyond the stock at both outlets, measured square to each end face before any lead arc.
- Observed: the persona found Open wall chain and used both measurements correctly. A top lip was rejected. On one later pick the persona reported 11 edges highlighted and one committed. The precise UI sequence remains unconfirmed. Separate tests cover [changing geometry and stacked lips](../../cam/workbench/tests/geometry-wire.test.mjs) and [rapid stock edits](../../cam/workbench/tests/browser/stock-edit.browser.mjs).
- At `deca36bc4`, roughing took an estimated 40:31, including about 14:21 of links. A separate flat-finish move reached Z391.9652. Increasing transfer height had changed the stock proof of the same descent. At `56963863f` the [linker](../../crates/chipwise-camcore/src/link/links.rs) chose a checked 0.741 mm link at Z−7. A genuinely obstructed crossing can still require a higher transfer. See [machine tests](../../crates/chipwise-camcore/tests/pipeline_collision/machine.rs).

### Switchback

[STEP](fixtures/switchback/part.step) · [Saved job](fixtures/switchback/job.chipwise.json) · 132 × 92 × 16

The west bay has two full-height islands and a floor at Z−4. The second channel turns from the front face to the right face at Z−5.5. The four counterbored mounting holes were supplied finished. The box replay still shows material in those holes.

- Initial task: machine both recesses and preserve both islands. Give the west bay 5 mm straight travel along each wall end. On the turning channel, get the tool center 4 mm outside each exit face while still on the straight finishing stroke.
- Revision: reduce combined roughing below 32 minutes with one tuning round. Keep the 3 mm maximum stepdown, allowances, tool, 6,000 rpm, cutting feed of 600 mm/min and plunge and ramp feeds of 150 mm/min. Allow a radial width up to 1.5 mm for this comparison.
- Observed: the first west wall pick selected all 21 edges. The two island walls shared a separate outside contour. One island needed Tab to reach the bottom lip. The persona changed both stepovers from 0.9 to 1.5 mm. The estimate went from 43:05 to 27:22 for roughing and finished at 39:22 overall. The saved job contains the tuned values. This is a recipe sensitivity result on one job. It does not justify changing every tool's defaults.
- Outstanding: a screenshot timed out during the first edit. Panel clicks sometimes missed. The 0.5156 mm stock view showed localized wall patches. Compare a fixed-time local section and posted geometry before diagnosing missing cuts.

## Measure the posted path

Use the final straight feed at wall depth, excluding the lead arc. Let **p** be the picked wall end, **c** its point after tool-center compensation, **t** the unit tangent pointing out of the cut and **q** the end of the straight stroke. At an entry, read the stroke in reverse.

- **Tangential extension** is the distance along the wall, `dot(q − c, t)`. Compare against the requested length.
- **Beyond stock bounds** is a minimum distance for the tool center past the setup blank's bounding rectangle. At the reached face with outward normal **n** and a point **b** on that face, measure `dot(q − b, n)`. A longer authored tangent remains in effect. Zero disables the minimum. This does not promise flute or fixture clearance.

Reference measurements from the posted paths at `56963863f`, rounded to 0.001 mm:

| Wall ends | Tangent travel | Normal distance outside stock |
| --- | --- | --- |
| Estuary south, two ends | 5.000 each | 2.200 and 5.569 |
| Estuary through, west pair | 4.000 each | 4.000 each |
| Estuary through, east pair | 5.508 and 3.108 | 4.000 each |
| Switchback west, two ends | 5.000 each | 5.554 and 4.275 |
| Switchback turn, front pair | 4.000 each | 4.000 each |
| Switchback turn, right pair | 3.216 and 5.175 | 4.000 each |

The independent check clipped posted feed motion at each floor within 0.02 mm in Z, tessellated arcs to 0.002 mm chord error and swept a 3 mm radius disk. Intersect the union with each selected floor polygon, excluding island interiors. Check the physical wall curves at mid-height and near the base with 0.05 mm XY tolerance. Exclude the artificial lines that close an opening in the floor polygon. Floor coverage was 99.999–100% and no wall length was missed at those slices. These measurements do not establish finish, load, grip or full-volume removal. The original measurement scripts were experimental. Compare the measured geometry even when the emitted lines differ.
