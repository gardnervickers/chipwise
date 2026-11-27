# Chipwise web-fable: an alternative workbench

An independent redesign of the Chipwise CAM workbench, built as a working prototype against the real
`chipwise-cam` API so it can be compared side by side with `cam/web-next`. It changes no server code.

## Run it

```sh
chipwise-cam serve --host 127.0.0.1 --port 8737      # or any running server
CHIPWISE_API=http://127.0.0.1:8737 node cam/web-fable/serve.mjs
# open http://127.0.0.1:8790   (add ?sample=manifold to jump straight in)
```

`serve.mjs` has no dependencies. It serves this folder, reuses three.js from `cam/web-next/vendor`, and
forwards `/api` to the CAM server, which only accepts same-origin requests. `PORT` changes the port.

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

- **Time based.** `Timeline` gives every move a duration from its length and its feed, plunge or rapid
  rate, scaled so each operation matches the server's cycle time. Playback advances seconds, and the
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
