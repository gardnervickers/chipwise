# Chipwise guided workbench

The native Chipwise CAM server includes this workbench, its viewport dependencies and the engagement simulator. Start it with a persistent workspace and open **Open the force-guided workbench** from the home page.

```sh
target/release/chipwise-cam serve --host 127.0.0.1 --port 8737 --workspace ./jobs
```

[Open the guided workbench](http://127.0.0.1:8737/guided/) · [Open the force-limit bracket demo](http://127.0.0.1:8737/guided/?sample=bracket&force=250)

For frontend development, run `CHIPWISE_API=http://127.0.0.1:8737 node cam/web-fable/serve.mjs`. This serves the editable frontend at port 8790. `PORT` overrides that port.

## Guided roughing

Open **Try guided roughing** on the start screen for the bracket demo, or select a generated roughing operation on your STEP job and choose **Compare roughing paths**. The workbench generates alternative paths against the same part, tool and stock history. **Faster cut** favors shorter cutting time at or below the current sampled peak chip section. If the current path cuts full width for a cutter diameter, it can recommend a replacement with higher peak chip section that avoids the sustained slot. **Lighter cut** favors the lowest sampled chip section and shows the time it costs.

Select a candidate to see its cutting path on the part and a marker at its sampled peak. Use **Use this path** to make it the job's roughing operation, or **Keep current** to dismiss the comparison. The normal undo and verification workflows apply. Force, when available, is an estimated revolution-average tangential load. The stock grid and path samples establish comparative evidence at their respective resolutions.

The workbench URL keeps the current job ID. Reopening it restores that job and its edits from the server workspace. The direct link that creates a fresh demo is `/?sample=bracket&roughing=1`. Guided comparison currently scores roughing with solid flat end mills on parallel or opposite fixed-axis setups. The cutter and material profiles come from the job.

**Force limit** compares paths for one roughing operation against a maximum cutting force in newtons. Enter a positive limit and choose **Find schedule**, or open `/?sample=bracket&force=250` to compare the bracket paths at 250 N. The planner varies feed along each path and ranks the passing candidates by scheduled operation time. The workbench shows the replayed peak against the requested limit, the peak before scheduling, the cutting feed range, operation time, and the peak location in the part view. The force and feed plots share an operation-time axis.

If a saved force limit becomes infeasible, **Recompare force limit** lets you compare alternatives. The panel identifies the uncapped reference and shows which candidates passed at the new limit.

The planner replays both the native motions and the posted G-code. The chart displays the replay with the higher peak. Hover, tap or use the arrow keys on the chart to see the time bin, peak force, maximum feed and tool-tip location. The marker follows the selected bin in the 3D view. Amber and blue path segments show slower and faster scheduled feeds.

This mode checks a modeled upper bound on resultant cutting force at sampled positions. Its peak differs from the revolution-average tangential force displayed for unconstrained comparisons. **Use this schedule** applies the selected proposal. On the operation, **Edit force limit**, **Clear limit**, and the usual **Undo** controls let you revise that decision. Existing stock review and export checks still apply.

## Preview an operation edit

Select **Rough stock** and use **Path strategy** at the top of Cutting to see what Automatic selected. For mesh roughing on rectangular stock, Automatic follows nested offset contours. Choosing **Adaptive** uses camlib’s engagement front to follow remaining material, with separate reporting for confined cuts and residual stock. **Raster** retains parallel passes.

Change a parameter such as strategy, stepdown, feed, or tool. Choose **Preview this cut** to play it before making changes. Switch between **Current path** and **Edited path** to see the paths and nominal times. Play the edited operation or scrub through the cut to inspect the remaining stock, including material removed by earlier operations. **Apply edits** saves the edit. Escape or **Discard** closes the draft.

The force comparison shows where a path cuts full width and how long contact persists. Its feed schedule holds the programmed feed through continuous contact when the allowed ranges overlap and uses available clear travel to prepare for the next cut. The transition summary identifies the acceleration assumption and any changes left to controller acceleration.

## What was wrong

The current workbench shows everything it knows at once: a four-step header with counts, a red banner of
blocker chips, a job settings table, a tree, per-row action buttons, a 15-field inspector with a source
badge on every field, two rows of viewport toggles and a five-tab dock. Nothing is more important than
anything else, so the part, which is the thing you are trying to make, gets about a third of the screen.

Playback steps by move number. Each tick teleports the tool to the end of the next move, long moves and
short moves take the same time, and the stock is a 48-cell grid of boxes. That is why it jumps.

## Design decisions

1. **The part is the subject.** One viewport takes all the space the operation list does not. Panels
   float over it and only appear when asked for. Stock is an outline, not a brown translucent box.
2. **Three steps, named for what you do: Plan, Simulate, Export.** Job setup is not a step. It is one
   summary block (material, stock, machine) that opens a sheet with ten fields.
3. **One status, one place.** A single pill says "Ready to post", "2 things to review" or what the
   planner is doing. The details live in a review list in Simulate, grouped ("Material left on the part,
   32 spots") instead of repeated per location, with notes folded away.
4. **An operation is two lines.** Name and time, tool underneath. State is shown only when it is not
   fine (no tool, skipped, edited). Reorder, skip, duplicate and delete live in the inspector footer,
   not on every row.
5. **The inspector starts with the five numbers people change:** spindle, feed, plunge, stepdown and
   stepover, plus chip load, surface speed and spindle load. Everything else is under "More settings".
   Calculated is the silent default. Only a value you changed gets a marker and a Reset. The reason
   for a number appears when you focus that field, not as a paragraph under every field.
6. **Toolpaths on demand.** Nothing is drawn until you pick an operation. Then you get that path, its
   rapids, and the faces it machines tinted on the part. "All toolpaths" is one toggle away.
7. **Plain words.** "Material left on the part", "Accept as intended", "Before you press cycle start".
8. **Quiet colour.** One accent. Amber and red are reserved for things that need a decision. Light by
   default with a dark theme on the toggle.

## Simulation

- **Time based.** `Timeline` uses each chord's programmed feed, including force-scheduled feeds, or the operation's feed and plunge rates on older servers. It scales travel times so each operation matches the server's cycle time. Playback advances seconds, and the
  tool position is interpolated inside the current move, so motion is continuous at any speed.
- **Travel between operations** is added as a rapid, so the tool does not teleport at a tool change.
- **Fine stock.** `Stock` is a 400-cell height field (about 0.26 mm on the manifold) drawn as one
  flat-shaded mesh, cut by sweeping the real cutter shape (flat, ball, bull, drill point, spot) along
  only the part of the move that elapsed this frame. Only the touched rows are re-uploaded.
- **Both sides.** A second field is cut from below, so the bottom setup removes real material. The
  part turns over between setups instead of the tool appearing underneath, and where the two sides
  meet the material is gone.
- **Scrubbing.** A snapshot of the stock is kept at the start of each operation, so dragging the
  timeline anywhere replays at most one operation. A full replay of the manifold takes about 50 ms.
- **What the running operation removed** is lightly tinted, with a short trail of path behind the tool.
- **Engagement** shows live contact angle, axial depth, projected end contact and removed volume per millimetre of travel. Choose angle or removal to jump to its sampled peak. The embedded workbench samples the engagement library in-process. The frontend development server starts its command-line adapter on demand. For that server, build the adapter with `nix develop -c cargo build --release -p chipwise-engagement` or set `CHIPWISE_ENGAGEMENT_BIN` to a built executable. See the [geometry contract and feeds example](../../crates/chipwise-engagement/README.md).
- **Compare to part** swaps in the server's verified stock, coloured where material is left.
- The camera orbits, pans and zooms with damping. Space plays, arrow keys nudge.

One playback step at 100x costs well under a millisecond of script on the manifold. I could only test
rendering with software GL in a cloud container, so frame rate on real hardware is unmeasured.

## What works against the real server

Import by sample, file picker or drop, with live progress. Edit operation parameters, tool, name,
order, skip, duplicate, delete, reset, undo and redo. Edit material, machine, coolant, stock margins,
work offset and origin, finish allowance, direction and auto deburr. Replan and re-verify on every
edit. Review and accept verification findings. Post, preview each program, download once the server
says the export is eligible, and open the setup sheet.

## Not done in this prototype

Adding operations and picking geometry in the viewport, fixtures and vise editing, tool library limits,
custom stock shapes, post options, saving and reopening a job file, and a narrow-screen layout. The
side walls of the simulated stock are a height field, so undercuts cannot be shown.

## Files

| File | Role |
| --- | --- |
| `js/main.js` | State, the three steps and their panels |
| `js/sim.js` | `Timeline`, `Stock`, `Playback` |
| `js/view3d.js` | Viewport, camera, toolpaths, tool, flip |
| `js/api.js`, `js/ui.js` | API client, DOM helpers and wording |
| `screens/` | Screenshots for the comparison |
