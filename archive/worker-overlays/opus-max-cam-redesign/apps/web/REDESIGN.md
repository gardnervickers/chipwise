# Chipwise browser CAM: redesign brief

Owner: Claude Opus 5.5 (UX + UI implementation), `apps/web/**` only.
Status: milestone 1, correction pass 1. This pass fixes the central scrubber, layout overflow and
the three source findings. The optional 267 simulation binding comes next and is not started.

## 1. Who and what

A machinist or CAM programmer with a 3-axis LinuxCNC mill brings one STEP part. They expect
recognition and toolpaths to be imperfect. They need to see what was recognized, fix it, choose
tools, **scrub through a visualization of the operations**, and take a checked program to the
controller. Throughout, they need to know what was checked and what was not.

Priorities, in order:

1. **Truthful.** Every status comes from an engine outcome bound to the current project content.
   Unknown, unchecked, not configured, not generated and clear stay distinct. There is no umbrella
   "verified".
2. **Scrubbing first.** The operation timeline is the primary work surface (the user's direction).
3. **Calm.** One accent colour and sentence-case labels. Status colour appears only where an
   outcome exists, and engine jargon lives in Developer.
4. **One project, one selection, one camera, one playhead.** Workspaces change emphasis, not context.

## 2. Product hierarchy (three workspaces)

```
Project (canonical ProjectStore document: the only source of intent)
├─ Part · Setup   STEP source, stock, work origin, fixtures (vise solids)
├─ Features       detected or authored holes, patterns, regions
├─ Operations     ordered; kind, tool, targets, enabled
└─ Outcome        derived, never saved: accepted result → posted paths, checks, NC
```

| # | Workspace | Question | Centre | Browser (left) | Details (right) |
|---|-----------|----------|--------|----------------|-----------------|
| 1 | Features  | What was found and how is it held? | part, feature faces tinted by machining op | Setup (stock, origin, vise) + recognized features with filters | feature / setup item |
| 2 | Toolpaths | How is it cut, and what happens when? | **operation timeline** + 3D playback | operations in program order | operation under the playhead |
| 3 | Program   | Is it ready, and what exactly runs? | same timeline + 3D | readiness, setup notes, download | NC listing linked to the playhead |

Simulation lives in the Toolpaths timeline: playback of the accepted posted motion, plus the
Show layers. Remaining stock is reserved there and arrives with the optional 267 binding.

## 3. The scrubber contract (central)

* **One authoritative cursor** (`state.cursor` = motion + fraction over accepted posted motion)
  drives everything at once, through one function (`setCursor`): clock, playhead, band fills,
  readout, the current-operation row and its progress, the details panel, tool + holder pose,
  path progress (done vs ahead) and the NC line. Nothing caches a copy.
* **Selection follows the playhead.** A click on an operation (list, band, issue, note) selects it
  and jumps to its first proven tool position. Any later scrub, step or playback moves the
  selection to the operation under the playhead. The playhead's row is the strong style; a
  different selection (for example a refused stub) is a quiet outline.
* **Native drag.** Pointer capture sits on a persistent track node. Bands, playhead and ruler are
  updated in place, never rebuilt mid-drag. A structural change of the same result and basis
  waits for release. If the result is retired or replaced (edit, undo, reopen, scenario, generate)
  or the basis changes, the held drag and its resume latch end at once, with no seek and no
  resume. Seeks carry the result and basis they were measured against. `pointerup`,
  `pointercancel`, `lostpointercapture` and window blur all end the drag, and a new press replaces
  a stale one. The drag never latches.
* **Playback.** One animation-frame loop, independent of drag state. Scrubbing while playing pauses
  for the drag and resumes on release. Play, pause, step (motion), ⇧-step (operation), Home and
  End, with speeds per basis.
* **Bases.** *Time* is nominal: posted F words, and the declared rapid rate for G0. It excludes
  acceleration, dwell and tool-change time. *Motions* gives every posted motion equal width.
  Operations that produced no posted motion are hatched stubs after the end, never given an
  invented duration.
* **Unknown stays unknown.** The approach after a tool change or program start is not in the NC.
  While the cursor is inside that anchor the tool is hidden and the readout says so. Its target is
  shown only when the next motion of the same program and tool proves it.
* **Layout.** The stage owns exactly its grid column (`minmax(0,1fr)`). The track is measured from
  its own box and re-laid out in place on every resize (ResizeObserver, plus first-layout retries
  and font load).
* **Markers.** Red ◆ is a refusal (opens the operation and centres its target). A hollow ◇ is an
  engine setup note (opens the operation's notes). Both are named in the ruler legend.

## 4. Interaction map

| Interaction | Behaviour |
|---|---|
| Workspace (click, `1`–`3`) | Keeps selection, camera and playhead. |
| Operation click (list, band click, double-click) | Selects and jumps the playhead into it (if outside). |
| Track press / drag | Seeks continuously across operations. A press without movement on a band also selects it. |
| Space · ← → · ⇧← ⇧→ · Home End | Play/pause · step motion · step operation · start/end. |
| NC line click (Program) | Moves the playhead to that line's motion. The listing follows playback. |
| Feature pick (view or list) | Highlights the feature and its operations (related rows, dimmed others). |
| Edit (tool, include) | One `store.transact`. The displayed result retires immediately and the timeline shows "Regenerate". |
| Undo / redo / reopen | Retire the displayed result. Selection persists by durable ID. |
| Save | Marked saved only after browser storage holds exactly the JSON. Otherwise "Not saved: …". |
| Generate (header, `G`) | Real compute client. stamp → resolve → compute → `acceptGeneration`, then re-checked against the store before display. |
| Issues · setup notes (status bar) | Issues are actionable problems. Setup notes are counted separately: engine advice such as supporting drilled holes, with Show actions. |
| Developer | Off by default. Provenance, stamps, fingerprints, log. |

## 5. Visual language

Light neutral chrome, white panels, `#E5E8ED` hairlines and one accent (`#2B6CE6`) for selection
and the primary action. Operation hues are shared by the list swatch, the timeline band and the 3D
path. Amber means attention, red means refused or failed, and green-teal is used only for
engine-established clear results with their scope. Grey means not checked or not configured.
Type is the system UI stack at 13 px with tabular numerals. Engine numbers in free text display
at ≤ 2 decimals, with the raw text in the tooltip.

## 6. Capability truth table

| Capability | State | Notes |
|---|---|---|
| Recorded sample (detection + 2 accepted results) | **Recorded, real engine** | `tools/record-sample.mjs`, accepted23 WASM in Node. Labelled "Recorded sample/result". Displayed only while the document is exactly the recorded content (fingerprint equal). |
| Canonical project, tool override/reset, include/exclude, undo/redo, revert | **Implemented, live** | One `ProjectStore`; transactions only. |
| Save / reopen in this browser | **Implemented, live** | Project JSON only; honest failure without storage. |
| Live open (267 build) | **Implemented, live** | Served STEP bytes → engine detection → `createDetectedProject` (default when the build has an engine; `?recorded` for recordings). |
| Generate | **Implemented, live** | 267: `options:{preview:false, simulation:{maxBytes:32 MiB}}`, accepted through the store gate and re-checked. accepted23: plain generation. |
| Operation timeline + scrub (live 267) | **Implemented, live** | `loadOperationTimeline` on the retained archive: bands from its `operationRanges`, native `{completed, fraction}` cursor, nominal time from frames (motion basis if unknown). |
| Tool + holder pose (live 267) | **Implemented, live** | `timeline.sample`: native tip + exact captured assembly through the captured transform. At a boundary the previous tool stays; the incoming operation is named, and the tool change isn't drawn. |
| Remaining stock (live 267) | **Implemented, live** | Coalesced `seekSimulation`. Conservative height field: opaque to the lower bound, translucent to the upper, empty floor columns empty. Lagging snapshots show their own cursor; stale ones are dropped. |
| Archive diagnostics (events) | **Implemented, live** | From captured metadata, kept while the result is current even if the timeline or stock is unavailable. Markers and Issues; Show seeks pre-event stock `{beforeCompleted, 0}` and draws the rejected trial curve, witness and trial tool as a separate overlay. |
| Posted paths + playback (recorded, or live without archive) | **Implemented** | `buildAcceptedToolpathGeometry`; posted-tip pose with the library assembly; unknown tool-change approach hidden. |
| Fixture check, readbacks, refusals, blocked ops, export gate | **Implemented** from engine fields | Posted prefix is never a job-wide clear. |
| Part gouge / remaining material | **Not configured** (engine says so) | Grey rows. |
| Controller / physical execution | **Not checked** | Always listed. |
| Engine setup notes | **Implemented** | Separate count, timeline ◇, inspector, Program "Before you run". |
| LinuxCNC download | **Implemented, live only** | `getCurrentLinuxCNCExportBundle`; disabled for recordings ("Download started" wording). |
| Feature corrections (`createFeatureEdits`) | **Pending** | Next binding step; section states what is unavailable (split, merge, partial re-recognition). |
| Machine-aware feeds | **Not active** | Library sample values, labelled. |
| Diagnostic probes (`probeSimulation`), inner-thread variant | **Not used** | Out of scope for this slice. |

## 7. Build, preview, checks

```sh
nix develop -c scripts/build-web.sh \
  --kernel-from .cache/browser-builds/redesign-kernel-reference \
  --output .cache/browser-builds/redesign-preview
# supervisor serves it (port 8802 is supervisor-owned):
nix develop -c python scripts/serve-web.py --port 8802 --directory .cache/browser-builds/redesign-preview
```

URLs: `/` (Toolpaths, playhead at 36 %), `?workspace=features|program`, `?scenario=no-parallels`
(the real refusal recording), `?basis=motion`, `?t=0.5`, `?dev`, `?generate=1`.

Focused checks, run against the built site:

```sh
# recorded/accepted23 preview (default CHIPWISE_SITE)
nix develop -c node --test --test-concurrency=1 apps/web/tests/{scrubber,drag-retirement,redesign,app-dom,engine}.test.mjs
# live 267 preview: real WASM in-process, one process per file (each fake worker owns its WASM)
nix develop -c scripts/build-web.sh --kernel-from .cache/browser-builds/redesign-simulation-kernel-reference --output .cache/browser-builds/redesign-live-preview
nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-live-preview node --test --test-concurrency=1 apps/web/tests/live.test.mjs
nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-live-preview node --test --test-concurrency=1 apps/web/tests/live-failed.test.mjs
```

The DOM tests use a fake DOM. They prove node identity, capture cleanup and cursor agreement,
not trusted-browser drag acceptance or layout. Those need the browser owner's capture at
1440 and 1280.

## 8. Handoff requests (outside `apps/web`)

1. Vendor three.js 0.184.0 into the build to drop the CDN import map.
2. Toolpaths reported as running past the stock/vise are drawn exactly as posted (MODEL mm, captured
   frames); the native bounds investigation owns the cause. No clipping or frame changes here.
