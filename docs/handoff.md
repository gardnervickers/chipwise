# Chipwise engineering handoff

**31 December 2026 · Last verified main commit [`ea319588e`](https://github.com/gardnervickers/chipwise/commit/ea319588eba3a9788d756ffd2dc999428d668c4e)**

**Start with geometry selection across the workbench.** A machinist should be able to tell which field owns the next click, what it already contains and how to replace a mistake. Prove this on a setup and an operation before spreading it across the remaining editors. Implementation of the shared selection behavior is still open.

Read [AGENTS.md](../AGENTS.md) for working agreements, the [kernel map](kernel.md#where-a-decision-belongs) for ownership and [roadmap #19](https://github.com/gardnervickers/chipwise/issues/19) for longer-term priorities. This handoff records the latest operator trial and where to resume.

## Check the starting point

The operator used a separate preview for the Relay Plate trial. Its setup editor saved several model bodies as `bodies.parts`. Main at the commit above accepts one `bodies.part`. The main replay used an isolated copy with the same single body `0.0`. Multi-body round trips on main remain unproven. Reconcile the setup and body-selection changes deliberately. The paused Quarter Turn preview also contains unrelated work on playback, controls and planning. Keep those changes and saved workspaces separate.

On the original Mac, locate the trial with `find ~/.codex/visualizations -path '*/human-trial-relay/operator-notes.md'`. Beside those notes are `Relay-Plate.step` and `adaptive-r1/review-links.md`. The latter indexes the saved revisions, screenshots and test logs. In the sibling `interactive-setup-11/` folder, `picks/three-models.step` exercises body selection. The full preview patch `relay-live-m.patch` is relative to `eeaacf469` and includes work already landed on main. Reconstruct it only as a separate reference.

These artifacts live outside Git. Review servers are temporary. Check the running binary, served bundle and job revision before drawing conclusions from an open tab. The five-axis Quarter Turn trial was paused when the operator switched to Relay Plate. Its end-to-end workflow remains unproven.

## First working session

1. Start with an empty job. In the multi-body preview, activate **Models**, pick two solids and deselect one. Hover the field, then click the Z-axis field and pick a planar face. The model count and selection should survive the transition. Repeat with a hidden or overlapping solid. Cancel setup, retry, create it once, undo and reopen.
2. On a fresh checkout, use [Bracket](../cam/samples/bracket.step) for the operation half. Pick a closed ledge contour, set its side and direction, choose a height reference, then return to Geometry. Duplicate it and replace the contour with a lower ledge. Its bottom should follow the new guide unless the operator pinned it. Check the resolved reference and actual cut depth.
3. Try an ambiguous junction, a wrong face and an incomplete open chain. Switch tabs mid-pick and discard the draft. Check that the camera still works, the previous operation is unchanged and the next viewport click cannot update a hidden field.

Start at [viewport picking](../cam/workbench/src/app/picking.ts), [geometry edits](../cam/workbench/src/app/geometry.ts), [setup creation](../cam/workbench/src/ui/CreateSetup.tsx) and the [geometry editor](../cam/workbench/src/ui/GeometryEditor.tsx). Follow the saved request through [machining intent](machining-intent.md). The field owns focus and feedback. The geometry consumer defines valid references, cardinality, order, direction and machining meaning.

### Selection behavior to implement

- Clicking a field arms it. Each valid viewport pick updates it immediately. Another field takes focus without an extra **Finish picking** action or required Escape. Leave Escape available for backing out of an incomplete interaction.
- For multiple items, click to add or remove and show a typed count such as **2 models**. For single items, show the selected reference and replace it on the next valid pick. Make removal and clearing explicit. Hovering a populated field highlights only its members.
- Apply the same interaction to bodies, axes, origins, faces, edges, chains, boundaries, heights, tool orientations and operation points. Preserve explicit open-chain completion, edge order and side choices where they convey geometry. Exercise picking during replanning and after a failed pick.
- Keep the work offset, orientation and origin distinct. Offer document orientation or **Z + X**, **Z + Y**, **X + Y**. Pick suitable straight edges or planar faces, flip directions and preview the frame.
- Support a direct point or a point assembled from references in the active frame. Try X and Y from a bore center with Z from a face, then three flats whose virtual intersection lies beyond a rounded corner. Preview the inferred point. Replace Z without losing X and Y. Recheck in a rotated setup and in an operation outside setup zero.

## Decisions already shipped

| Area | Behavior to preserve |
| --- | --- |
| 2D Contour | A closed, unambiguous level loop is the default. Keep Open chain and Single edge. One full-depth track per guide is the starting point. Multiple depths controls axial levels. Roughing passes controls lateral preparation. |
| Optional settings | Enabling a mode reveals its dependent fields. Disabled settings retain authored values without affecting planning. An existing explicit roughing stepover can keep roughing enabled on reopen. |
| Heights | Facing follows Model top, Contour follows its guide and new whole-model Adaptive follows Model bottom. Preserve signed offsets, picked floors and explicit overrides. Older jobs can retain Feature floor. Trace follows its guide and signed tip depth. Surface contact limits and cutting floors reset independently. |
| Adaptive | Reachable blind-slot floors survive roughing level selection. Group repeated missed entries by opening and let the operator locate them. Maximum stepdown controls the increment. Bottom height controls the extent. |

**Keep warnings and give them context.** This was the operator's final preference. Say what was affected, where, why and which action could change the outcome. Distinguish a deliberate allowance, a depth limit and material missed inside the request. Keep the short summary visible and put evidence on demand. Avoid suggesting a smaller cutter unless the geometry supports that explanation.

## Other open UX work

| Area | Operator expectation |
| --- | --- |
| Setup completion | Successful Create or Done closes the editor. Keep failed edits available for correction. Before the first setup emphasize **Add setup**. Afterwards emphasize **Add toolpath** for the active setup and keep **Add setup** secondary. |
| Machines and tools | Show one generic sample per axis count, retain the operator's machines and offer **Create machine** in the picker. Replace the horizontal tool rack with a cutter silhouette beside each searchable row. |
| Stock grid | Move the control out of the first-setup flow toward Display. Explain any effects on computation or replanning before presenting it as a visual preference. |
| Initial geometry | Start Facing at **Part top** and Adaptive at **Whole setup model**. Check the actual saved scope on main. A named bottom height alone does not choose the machining area. Preserve explicit overrides. |
| Operation editor | Make Motion estimate and Machining target available once per operation. Keep illustrations and add a short practical use for unfamiliar options such as Final skim. Check that Facing has one clear depth control and that an existing independent stock-removal limit stays accessible. |

## Evidence and stopping conditions

The Relay Plate is a 108 × 72 × 16 mm part with a rounded exterior, stepped ledge, open pocket, island, slots and counterbores. The trial used a centered 118 × 77 × 25.5 mm blank, 2 mm above the model, with G54 at the stock's top front-left corner.

- **Revision 6.** After facing, a 6 mm rougher with 0.25 mm floor stock reached G54 Z −13.75 at five blind-slot probes. Before the fix it stopped at −12.2501. Model bottom + 0 reached −17.75 on the perimeter and through-slot. The missed-entry markers described five openings with insufficient ramp room. Reserving holes also protects their counterbores.
- **Revision 9.** The eight-edge contour retained a 20 mm roughing stepover. Disabling Roughing passes reduced 156 cutting segments to 37 at the same Z −18. Count actual traversals as well as blocks. A separate posted acetal case split a corner arc and still completed exactly one lap.
- **Verification.** NixOS passed 4,987 Rust tests, three doctests, 670 workbench unit tests, 1,068 Python tests and 102 Chromium tests. The 27 fast CAM acceptance cases had no failing changes. The run skipped 112 Rust and two Python tests. Suite time was 421 seconds against the 300-second advisory budget. These are software checks. No physical cuts were made.

## How to split the next round

Use one coordinator. Give one owner the shared selection behavior. A second can work on point construction once the field contract is clear. The machine picker and tool rows are independent of that work. Keep a different consumer for the first integration challenge.

Run [focused checks on NixOS](integration.md#run-from-the-mac) from the repository root. Include new untracked inputs with `--add` before the command separator.

```sh
python3 scripts/workstation.py -- node scripts/workbench-browser.mjs --timeout 900 \
  cam/workbench/tests/browser/create-setup.browser.mjs \
  cam/workbench/tests/browser/geometry-workflows.browser.mjs \
  cam/workbench/tests/browser/geometry.browser.mjs \
  cam/workbench/tests/browser/operation-point-picks.browser.mjs \
  cam/workbench/tests/browser/heights.browser.mjs
```

Follow with [a blind operator trial](../cam/acceptance/trials/README.md#exploratory-trials). Record the first wrong turn, recovery, saved selections and generated result. Update this file when the next verified baseline lands.
