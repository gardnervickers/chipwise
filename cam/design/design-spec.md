# Chipwise CAM — UI design spec (v2)

Status: design for implementation by Codex. Mockups: `mockups/01-workbench` … `05-post` (`.html` + `.png`, 1600×1000). `mockups/chipwise.css` is the normative style sheet. Copy its tokens and component classes rather than re-inventing them.

## 0. Principles

1. **Auto first, then edit.** Opening a STEP file runs: units check → feature recognition → stock → setups → default material, machine and post → suggested operations with tools and feeds/speeds → **background verification (simulation + collision/gouge check)**. Best case is **2 clicks from STEP to G-code**: *Open STEP…* → *Post G-code → / Download*.
2. **Always show the next step and what blocks it.** A readiness strip under the top bar always says READY TO POST / NOT READY / RE-PLANNING / VERIFYING. It lists each blocker as a button that jumps to the fix.
3. **Every setting is a labelled form control.** The viewport is a convenience. Each canvas action (pick a face, draw a keep-out, set the origin) also has a form or button path.
4. **State is text.** Colour always comes with a text tag (`OK`, `Note`, `Problem`, `Calc`, `Override`, `Job`, `Auto`, `Invalid`).
5. **Edits apply live.** A field commits on Enter, blur, or a radio/select change. No Apply buttons except in destructive dialogs. Each commit re-plans the affected operations, then re-verifies, and can be undone (Ctrl+Z).
6. **Job-level intent beats per-op tinkering.** Shop challenges mostly map to one job setting (material, coolant, carousel, power, offset, fixtures, roughing preference) that changes every operation. Per-op overrides remain possible and visible.

## 1. Layout (desktop, designed at 1600×1000, min 1280×800)

```
┌──────────────────────────── Top bar 52px ────────────────────────────┐
├──────────────────────── Readiness strip 40px ────────────────────────┤
│ Job tree     │ Viewport / main view                  │ Right panel   │
│ 288px        │ flex                                  │ 392px         │
│ (scrolls)    │                                       │ (Job setup:   │
│              │                                       │  800px, 2 col)│
├──────────────────────── Bottom dock 196px (collapsible to 36px) ─────┤
```
CSS grid: `grid-template-rows: 52px 40px 1fr 196px; grid-template-columns: 288px 1fr 392px`. When **Job setup** is open, the right column widens to 800px (`.app.wide-insp`). The viewport stays visible and shows stock, fixtures and origin. Below 1400px wide, Job setup becomes one column at 560px.

Tokens (from `chipwise.css`): ground `#0e1217`, panel `#151a21`, raised `#1c232c`, line `#28303a`, text `#e8ecf1`, muted `#a0aab8`, accent `#5aa9ff`, ok `#4ade80`, warn `#ffb020`, bad `#ff6b6b`, override `#c792ff`. Fonts: IBM Plex Sans/Mono if installed, otherwise system-ui/ui-monospace. Do not load web fonts; the app must work offline. Base size 13px; numbers use mono.

## 2. Happy path

| # | User does | UI response |
|---|---|---|
| 0 | Empty state: centre card "Open a STEP file to start" with **Open STEP…** button, drag-and-drop zone, and 3 **Try a sample** buttons (bracket, manifold, mold) | — |
| 1 | Opens `bracket.step` | Full-screen progress overlay with named phases and a % each: *Reading STEP → Recognising features → Planning 10 operations → Calculating feeds → Verifying*. The overlay closes after *Planning*; verification continues in the readiness strip. |
| 2 | — | Lands on step **2 Toolpaths** (01-workbench). Info note in the viewport: "Imported bracket.step. Generator suggested 10 operations for 14 features with feeds for Al 6061-T6. Verified in background: no collisions." |
| 3 | Reviews ops; optionally edits | Inspector on the right. Each edit → op shows `re-planning…` → strip shows VERIFYING n% |
| 4 | Clicks **Next: Simulate →** (optional) | Step 3. Stock-removal playback. Problems list. |
| 5 | Clicks **Post G-code →** in the strip, or **Next: Post** | Step 4. LinuxCNC preselected; checks list; **Download** |

The stepper (top bar) is navigation, not a wizard: every step is clickable at any time. Each stepper button has two lines: the step name, and a status line in colour **and** words, e.g. "Verified · 0 problems", "2 errors · 1 warning", "Blocked", "Out of date".

## 3. Regions and controls

### 3.1 Top bar (52px)
Left to right:
- `Chipwise` wordmark.
- File block: name (bold) and the line "120 × 80 × 25 mm · 14 features · 2 setups".
- Stepper `nav[aria-label="Workflow steps"]` with 4 buttons: `1 Job setup`, `2 Toolpaths`, `3 Simulate`, `4 Post`. The current step gets `aria-current="step"`. The accessible name includes the status line ("Step 3: Simulate. 2 errors · 1 warning").
- Spacer.
- `Undo` (Ctrl+Z) and `Redo` (Ctrl+Shift+Z). Each tooltip and accessible name names the action, e.g. "Undo: change feed of op 2".
- `Open STEP…`: file input (accepts .step, .stp, and job .json). Drag-and-drop works on the whole window.
- `Save job`: downloads `bracket.chipwise.json`, which holds the job and all edits. Re-opening it with the STEP file restores everything.
- Primary button whose text depends on the step: `Next: Toolpaths →`, `Next: Simulate →`, `Next: Post →`, `Download .ngc →`.

### 3.2 Readiness strip (40px, `role=status`, `aria-live=polite`, id `readiness`)
Background and state word by state:
| State | Bg | Word | Shown when |
|---|---|---|---|
| ready | green | `READY TO POST` | all ops generated, verification current, 0 unacknowledged errors |
| ready+notes | green | `READY TO POST` + `Note` chips | notes don't block (e.g. floating tap holder) |
| working | amber | `RE-PLANNING` / `VERIFYING 40%` | request in flight |
| blocked | red | `NOT READY` | invalid value, op refused or blocked (no tool, unreachable), collision, gouge, or confirmed unexplained excess stock awaiting review |
Each blocker is a `button.issue` with a tag (`Fix`, `Collision`, `Gouge`, `Wait`, `Check`) and one sentence. Clicking it selects the op or field and focuses it, or jumps the simulation to the move. A right-aligned `Post G-code →` button is enabled when the state is ready. When blocked, it reads `Post anyway…`, which needs a confirm dialog listing the blockers. Post is never offered while the model is stale (pending request).

**Blocking rules.** Invalid input, refused or blocked operations, collisions, gouges over tolerance, and machine travel, RPM or feed violations block posting. Confirmed excess stock on the finished part blocks posting until a checked operation removes it or the user accepts it. Planned finish stock for a later finish, holding tabs, and deliberately protected keep-out material are intentional. Uncertain operations, tapping mode notes, and long tool stickout can be shown as notes. Accepted review items leave the readiness strip.

### 3.3 Job tree (left, 288px)
**Section "Job settings"**: a definition list, always visible, one row per job-level setting, each with a link-button that opens Job setup scrolled to that section:
`Material: Al 6061-T6 [Change]`, `Machine: Tormach 1100MX [Change]`, `Post: LinuxCNC [Change]`, `Stock: 124 × 84 × 27 [Edit]`, `Offset: G54 · top-center [Edit]`, `Coolant: Flood M8 [Change]`, `Fixtures: Vise (auto) [Edit]`, `Tools: Full library (24) [Limit]`. Button accessible names are "Change material", "Edit stock", "Limit tools" and so on. The header link `Edit all` opens Job setup at the top.

**Setups**: a heading row per setup, e.g. "Setup 1 · Top (vise)", with the total time on the right. Under it, `ul[role=listbox]` of ops. Each op row shows:
- number, name, time;
- meta line: tool and key parameter;
- status line: tag plus words: `OK generated` | `Note 1 note` | `Problem <reason>` | `New re-planning…` | `Disabled` | `No tool` | `Refused: <reason>`. The left edge bar carries the same colour.
- The selected row shows an always-visible action row: `↑ Up`, `↓ Down`, `Duplicate`, `Disable`/`Enable`, `Delete`. No hover-only affordances. Drag-to-reorder is an extra, not the only way.
- Below each setup: `+ Add operation…` (menu, see 3.6) and `Re-suggest all` (re-runs the generator for this setup, keeping locked/edited ops; confirm dialog lists what changes). After the last setup: `+ Add setup` (dialog: side Top/Bottom/Front/Back/Left/Right, fixture).

Disabled ops are struck through and excluded from post. Ops edited by the user show a small `Edited` tag. `Re-suggest` keeps them unless the user ticks "replace edited ops too".

### 3.4 Viewport (centre)
- Top-left: **Select** segmented control `Faces | Edges | Features` (keys 1/2/3). In Simulate, this is replaced by display toggles `Stock (removal)`, `Tool + holder`, `Toolpath trail`.
- Top-right: camera `Iso | Top | Front | Right | Fit (F)`.
- Bottom-left: layer toggles, each a `button[aria-pressed]` whose label shows `✓` when on: `Part`, `Stock`, `Fixtures`, `Toolpaths`, `Rapids`, `Selected op only`, `Origin`.
- Bottom-right: legend with colour **and** op name.
- Click selects; Shift-click adds to the selection; Esc clears. Hover shows nothing essential.
- **Selection context bar** (02-inspector): floats at the top centre whenever something is selected. Text: "Selected: 2 faces — F14 planar, Z 14, 55 × 80 mm · …" plus `Clear (Esc)`. Buttons, depending on selection type:
  - Faces: `+ Finish pass`, `+ Chamfer edges` (edges of the faces), `+ Operation for faces…`, `Exclude region (keep-out)`, `Select similar (all top faces)`, `Set as origin`.
  - Edges: `+ Chamfer edges`, `+ Contour along edges`, `Select similar (all hole edges / all top outer edges)`.
  - Features (hole, pocket, slot, boss): `+ Operation for feature…`, `Show ops using this`, `Exclude feature` (no ops touch it).
  - Vertex: `Set as origin`.
- **Form alternative to picking:** the inspector's "What it machines" `Edit…` opens a checklist dialog of all faces, edges and features with ids, type, Z and size. It has filters: `All top faces`, `All hole edges`, `All outer top edges`, `All holes Ø…`. Agents can do every selection without the canvas.
- **Drawing a keep-out:** in Top view, `Draw in view` (Job setup) enables drag-a-rectangle. The result appears as a typed row in the fixtures table immediately.

### 3.5 Operation inspector (right panel, step 2)
Header: `Op N` (mono), name text input (`aria-label="Operation name"`), status tag. Sections in order (01, 02 mockups):

1. **What it machines**: `Features`/`Faces`/`Edges` summary + `Edit…`. `Avoid`: "Job fixtures + keep-outs (n)" `Job`; `Limit to region`: "Whole part" + `Add…` (containment box typed X/Y min/max or picked).
2. **Tool**: `Tool` select listing tools allowed by the carousel restriction. Each option reads "T1 · Ø10 3FL flat endmill · 30 mm flute". Tools that can't do the job are shown disabled with the reason. `Stickout` (number, `Calc` = shortest that reaches; hint explains the calculation).
3. **Strategy** (fields depend on the op kind; see table below). Shared fields: `Strategy` select, `Stepover` or `Radial engagement` (% with mm shown), `Stepdown`, `Cut direction` Climb|Conventional, `Leave on walls`, `Leave on floors`, `Entry`.
4. **Feeds & speeds**. The header shows the source: "Al 6061-T6 · Tormach 1100MX". Fields: `Spindle (rpm)`, `Feed (mm/min)`, `Plunge / ramp`, plus read-outs `Chip load`, `Surface speed`, `MRR`. Spindle power shows as text ("0.9 / 1.1 kW (82% — OK)") with a meter.
   - Each value has a source tag: `Calc` (from the calculator), `Override` (user-typed; purple field) with the line "Calculated: 2 130 mm/min [Reset to calculated]", `Job` (inherited from a job setting), `Auto` (generator choice).
   - Section link: `Reset all to calculated`.
   - Validation: out-of-range values get a red field, an `Invalid` tag, and a sentence with a one-click fix ("Use 1120 (calculated)"). Invalid values are kept and shown, never silently dropped (backend contract).
5. **Heights & linking**: `Clearance Z` (Auto = above the highest fixture + 5 mm), `Retract Z`, `Lead in/out`, `Coolant` (default "Job: Flood").

**Fields by op kind** (label text exactly as listed):
| Kind | Strategy section fields |
|---|---|
| Facing | Stepover %, Stepdown, Total depth (`Calc` = stock top offset), Pattern Parallel/Spiral, Pass angle (° from X), Linking One-way/Zig-zag |
| Pocket / Adaptive / Rest | Strategy (Adaptive / Offset pocket / Zig-zag pocket / Rest machining), Radial engagement %, Stepdown, Cut direction, Leave on walls/floors, Entry (Helix/Ramp/Plunge), Rest from (prev tool) |
| 3D rough / rest rough | Strategy, Stepdown, Stepover, Leave (radial/axial), Containment |
| Contour | Side Outside/Inside/On, Cut direction, Stepdown, **Finish passes** (n), **Finish stepdown** (Full depth / value), **Spring passes** (n), Leave, Lead in/out, **Tabs**: checkbox `Holding tabs`, `Count`, `Width`, `Height`, `Placement` Auto evenly / Pick in view / Typed positions table |
| Flat finish | Surface finish Ra (µm) → Stepover `Calc`, Pattern Parallel/Offset/Spiral, Pass angle, Linking One-way/Zig-zag, Cut direction, Stock to leave, Passes, Spring passes, and a roughing-allowance check note with `Change roughing allowance…` |
| 3D finish | Pattern Parallel / Waterline / Scallop / Pencil / Spiral / Radial, Stepover or Scallop height, Ra target, Pass angle, Linking, Slope limits (min/max °), Cut direction |
| Drill / Peck / Spot | Cycle (G81 / G83 peck / G73 chipbreak / G82 dwell), Peck, **Dwell (s)** (default 0; plastics: 0), Depth (through + breakthrough mm), Retract R |
| Tap / Thread mill / Bore | Thread (M6×1), Mode (Rigid G84 / Floating holder / Thread mill), Depth |
| Chamfer / Deburr | **Edges** (checkboxes with counts: `All top outer profile edges (8)`, `All hole edges (12)`, `Selected edges`), `Chamfer width` (mm), `Angle` (°), `Tool tip offset`, Tool (filtered to chamfer mills / spot drills) |

### 3.6 Add operation
`+ Add operation…` opens a menu (keyboard navigable, also `A`) grouped as: *2D*: Facing, Adaptive pocket, Pocket, Rest pocket, Contour, Slot, Chamfer/deburr, Flat finish; *Holes*: Spot drill, Drill, Peck drill, Tap, Thread mill, Bore/Helical; *3D*: 3D rough, Rest rough, Parallel, Waterline, Scallop, Pencil. When geometry is selected, the new op targets it. Otherwise the inspector opens with "What it machines: nothing selected — [Pick in view] [Choose from list…]". New ops are placed in a sensible order (rough → finish → holes → chamfer) and the note says where ("Placed after op 3, before drilling. Move…").

### 3.7 Job setup (step 1; 03-job-setup)
Opened from stepper step 1, any Job-settings link, or `J`. Right panel 800px, two columns, each section with an uppercase header:

**Column 1**
- **Material**: searchable select `Material`. Groups: Aluminium, Steel, Stainless, Titanium, Brass/Copper, Plastics (Delrin/POM, Nylon, PEEK, HDPE, Acrylic), Other. After a change, a note shows: "Changed from Al 6061-T6: 27 feeds/speeds recalculated, recommended coolant: Flood, cycle time 16:04 → 41:30. [Undo]". Overridden per-op values stay overridden and are listed: "2 overrides kept — [Reset them]". Checkbox `Use the shortest tool stickout that reaches` (default on).
- **Machine & post**: `Machine` select (profiles) + inline editable `Spindle power (kW)`, `RPM range` (min, max), `Max feed`, `Rapid`, `Travel X/Y/Z`, `Rigid tapping` checkbox, `Tool changer slots`; `Postprocessor` select; link `Manage machines…`; edits apply to this job, and `Save as machine` keeps them.
- **Stock**: `Stock shape` select (Box: offset from part / Box: fixed size / Cylinder / From STEP body). Offset fields: `Sides (X, Y)`, `Top +Z`, `Bottom −Z` (expander `Per side…` gives +X −X +Y −Y separately). A result line shows "130 × 90 × 28 mm. Facing removes 3 mm top; contour clears 5 mm sides."
- **Work offset & origin**: `Work offset` select G54–G59, G59.1–3. `Origin X` Min X | Center | Max X, `Origin Y` Min Y | Center | Max Y, `Origin Z` Stock top | Part top | Bottom; `Custom…` gives typed XYZ. A hint names the reference body (stock). Origin is also settable from the viewport context bar (`Set as origin`).

**Column 2**
- **Coolant**: `Flood (M8) | Mist (M7) | Air blast (M7) | Off`. Changing it recalculates feeds (dry factors) and the post output.
- **Machining preferences** (job-wide defaults that the generator and existing ops follow unless an op overrides them): `Pocket roughing` (Adaptive / Offset / Zig-zag), `Max engagement %`, `Finish allowance`, `Cut direction`, checkbox `Suggest deburr chamfers on all edges`, `Finish passes for plastics: single full-depth, no spring pass` (auto-on for plastics).
- **Fixtures & keep-out**: `Vise grip depth` (mm), `Vise jaws` (width mm, along X|Y). A computed line reads: "Lowest allowed cut on sides: Z −22.0 (stock top − (28 − 6))". Table columns: `Name | Ctr X | Ctr Y | Size X | Size Y | Height | Delete`. Every cell is a number input, with accessible names like "C1 centre X". Buttons: `+ Clamp` (defaults 25×15, height 20), `+ Keep-out box`, `+ Keep-out at part corner…` (dialog: corner −X−Y/+X−Y/−X+Y/+X+Y, size X, size Y, depth "all"/value), `Draw in view`. Each item has an `Applies to` select (All ops / chosen ops) in its row expander. Coordinates are in the part frame with the chosen origin, stated in the hint. Fixture changes re-plan with avoidance, raise Clearance Z automatically, and re-verify against them.
- **Tools available**: checkbox `Use only checked tools (machine carousel)`, a checklist of library tools (search box when > 12), `Tool library…`. When restricted, ops with no possible tool become `No tool` with a reason, and the note "With these tools: … have no tool → disabled. [Show ops]". Optional `Max stickout`.

`Close (Esc)` returns to the previous step. There is no Save button: every change is live and undoable.

### 3.8 Simulate (step 3; 04-simulate)
- Viewport: stock removal, tool and holder. Problem annotations are text labels in the view ("#1 Collision — holder × clamp C2").
- Right panel **Simulation**: header status ("Current · checked the latest program" or "Out of date — re-running 40%"), tag `3 problems`.
  - `Colour stock by`: Deviation | Operation | Plain. The legend has text: "On size (±0.02 mm)", "Material left (> 0.02 mm) — 2 areas", "Gouge: cut into part — 1 area", "Fixture". `Tolerance` number input.
  - The **Problems** list is ordered by severity and program order. Each item shows a tag (`Collision`, `Gouge`, `Left`, or `Limit`), a title and available op, line and geometry details. Jump to the move, open its operation, or apply a suggested fix when available. Use `Accept remaining material` to review the checked stock, or `Accept (mark OK)` to review a note.
  - **Now at**: Time, Op, Line (the G-code text), Tool.
- Dock Timeline: `▶ Play` (Space), `◀▮`/`▮▶` step move (←/→), `Speed` select, op lanes (buttons "Jump to 2 Adaptive roughing") with problem markers `#1` on lanes, scrub `input[type=range]` with label "Program position". A text line shows the current move: tool, S, F, XYZ, engagement, power, G-code line. Keys `[` and `]` jump to the previous/next problem.
- The op tree shows problem tags on the affected ops.

### 3.9 Post (step 4; 05-post)
- Centre: **Program preview**. A section nav lists program sections with line numbers. The code view has op section headers highlighted and collapsed runs shown as `…` (click to expand). `Jump to` op select, `Search G-code` input, `Copy`. The line under the sim cursor is highlighted.
- Right **Post G-code** panel:
  1. Primary `Download bracket_setup1.ngc + bracket_setup2.ngc` and `Download setup sheet (text)`. Both are disabled with the reason when not ready.
  2. **Postprocessor**: radio list showing name, origin (`built-in`/`plugin` with path) and extension: LinuxCNC, Generic Fanuc, Grbl 1.1, plus installed plugins. Link `Add postprocessor…` explains the plugin folder and format.
  3. **Program options**: `Program number`, `File name`, `Setups` (One file per setup / One file with M0 between setups), read-only `Work offset` and `Coolant` with `Job` tags (link to change), checkboxes `Comments with op names & tools`, `Tool change safe retract (G28 Z)`, `Line numbers`, `Arcs as G2/G3`. Post-specific options come from the post's schema.
  4. **Checks before download**: one row per check with `Pass`/`Note`/`Fail`/`Info` and a sentence. Notes have `Acknowledge`. The checks include "Posted code re-simulated: matches toolpaths" (the decoded G-code re-check).

### 3.10 Bottom dock (196px)
Tabs: `Timeline`, `Problems (n)` (same list as 3.8, available in every step), `Job summary (text)`, `G-code`, `Log`. `Collapse ▾` shrinks it to the tab bar.

**Job summary (text)** is a `<pre aria-label="Job summary as text">` that renders the whole job state as plain text and updates live:
```
JOB <file> — <size> — <material> — <machine (kW, rpm range)> — post <post> — <WCS> origin <where> — coolant <mode>
STATUS: READY TO POST | NOT READY — <blockers…> | VERIFYING n%
FIXTURES: V1 vise grip 6 jaws 150 X · C1 clamp ctr(0,-42) 25×15 h20 · K1 keep-out ctr(-50,-30) 20×20
TOOLS: carousel only: T1 T2 T3 T4 T5
SETUP 1 Top (vise)  13:46
  n Name   Tool   S rpm  F mm/min[*=override, !=invalid]  ap  ae  pattern/angle/linking/dir  allowance  tabs  status
```
It is also served as `GET /api/jobs/{id}/summary.txt` and offered as a download in Post. This is the main channel for checking the job without reading the canvas.

## 4. States

| Situation | Display |
|---|---|
| No file | Empty centre card + sample buttons; stepper disabled except 1; strip: "Open a STEP file to start" (neutral) |
| Loading | Overlay with named phases and %, `Cancel` button |
| STEP unreadable / units missing | Red card in centre: reason sentence from server ("STEP declares no length unit; refusing to guess"), `Open another file`; no partial model |
| Planning error for an op | Op row `Refused: <reason>` (or `No tool`, `Unreachable`), inspector top note in red with the reason and suggested fixes; other ops are unaffected; strip NOT READY |
| Request in flight | Affected ops `re-planning…`; strip `RE-PLANNING`/`VERIFYING n%`; Post buttons disabled with text "Waiting for current program"; the displayed toolpaths dim to 70% opacity |
| Verification stale (user edits during sim) | Simulate header "Out of date — re-running"; problems list kept but greyed with a label "from previous program" |
| Server down | Strip red "Server not reachable at localhost:8737 — retrying in 3 s [Retry now]"; inputs stay editable and edits queue |

## 5. Accessibility and agent-drivability (hard requirements)
- Each control has a visible label and a matching accessible name. Number inputs are `type=number` with `aria-label` that includes the unit context ("Stock offset top"). Sliders are never the only input.
- Segmented controls are `role=radiogroup` with `role=radio` + `aria-checked`. Toggles use `aria-pressed`. Op lists use `listbox`/`option` + `aria-selected`.
- Nothing is hover-only. Action rows are visible on the selected item, and tooltips only repeat visible text.
- Each canvas interaction has a form path (selection dialog, typed fixtures, origin radios, typed tab positions).
- State changes are announced through `#readiness` (`aria-live=polite`). Dialogs trap focus and close on Esc.
- Stable ids for key controls: `#readiness`, `#next-step`, `#step-setup|paths|sim|post`, `#material`, `#machine`, `#post-processor`, `#wcs`, `#coolant`, `#download`, `#job-summary`.
- Colours are never the only signal. Every coloured state has a text tag.

## 6. Keyboard shortcuts
| Key | Action |
|---|---|
| Ctrl+O | Open STEP | 
| Ctrl+S | Save job |
| Ctrl+Z / Ctrl+Shift+Z | Undo / Redo |
| J | Job setup |
| 1 / 2 / 3 | Select Faces / Edges / Features (when the viewport is focused) |
| A | Add operation menu |
| ↑/↓ in op list | Select previous/next op; Alt+↑/↓ moves the op |
| Ctrl+D / Delete | Duplicate / delete op (Delete asks for confirmation) |
| F | Fit view; T/I = Top/Iso |
| Space | Play/pause simulation |
| ← / → | Step one move; Shift = one op |
| [ / ] | Previous / next problem |
| Esc | Clear selection / close panel |
| Ctrl+Enter | Go to the next step (same as the primary button) |

## 7. Challenge → how the user does it
"Strip" is the readiness strip. Every challenge ends with: strip shows READY TO POST → `Post G-code →` → `Download`.

| id | Steps (interactions) |
|---|---|
| **material-ti** | (1) Job settings `Change material` → (2) `Material` select = "Ti-6Al-4V (titanium, grade 5)". The note confirms the recalculation, and the coolant recommendation becomes Flood. (3) Coolant = `Flood (M8)` if not already set. `Use the shortest tool stickout that reaches` is on by default, and each op's `Stickout` shows `Calc` with its hint. |
| **material-delrin** | (1) `Change material` → (2) "Acetal / Delrin (POM)". The Plastics preset sets high feeds and rpm, dwell 0 on drilling cycles (G81, not G82), and sets `Finish passes for plastics: single full-depth, no spring pass` on, so the finish ops get `Passes 1`, `Finish stepdown Full depth`, `Spring passes 0`. To check: open any contour op and see those fields with the `Job` tag. |
| **finish-ra** | (1) Select `Faces`, click a top face (or use the context bar `Select similar (all top faces)`, or the `Edit…` dialog filter `All top faces`) → (2) `+ Finish pass` → (3) inspector: `Surface finish Ra` = 0.8 (stepover `Calc`), `Cut direction` = Climb (default). The note shows "Roughing before this leaves 0.2 mm". If it differs, `Change roughing allowance…` sets 0.2 on the preceding roughing ops (or set Job setup → `Finish allowance` 0.2). |
| **finish-pattern** | (1) Select the large top face → `+ Finish pass` (or open the existing Facing/Flat finish op) → (2) `Pattern` = Parallel, `Pass angle` = 0 (° from X) → (3) `Linking` = One-way. The hint confirms "every pass runs +X … no direction reversals". |
| **chamfers** | (1) `+ Add operation…` → `Chamfer/deburr` (or select edges → `+ Chamfer edges`) → (2) tick `All top outer profile edges` and `All hole edges` → (3) `Chamfer width` 0.5, `Angle` 45, Tool = 90° chamfer mill. Alternative: Job setup → `Suggest deburr chamfers on all edges`. |
| **exclude-region** | (1) Job setup (`Edit fixtures`) → (2) `+ Keep-out at part corner…` → corner −X−Y, 20 × 20, depth all → OK. Alternatives: select the corner face region in the viewport → `Exclude region (keep-out)` and type the size, or `+ Keep-out box` and type the centre and size in the table. Applies to all ops. |
| **clamps** | (1) `Edit fixtures` → (2) `+ Clamp` twice → (3) type C1: Ctr X 0, Ctr Y −(stock half-width), Size 25 × 15, Height 20; C2 the same with +Y. Clearance Z rises automatically above the clamp top + 5. Simulation checks rapids and the holder against the clamps. Any hit shows as a `Collision` blocker with `Fix: raise clearance…`. |
| **vise-low-grip** | (1) `Edit fixtures` → (2) `Vise grip depth` = 6, `Vise jaws` = 150 along X. The line "Lowest allowed cut on sides: Z …" shows the limit. Contour ops clamp their depth to it, and the jaws are collision-checked. If the outside profile can't reach the full depth, the op shows `Note: depth limited by vise; finish the rest from a second setup`. |
| **tool-limit** | (1) Job settings `Limit tools` → (2) tick `Use only checked tools` → (3) check the 5 tools (search box) and uncheck the rest. Ops re-plan with the allowed tools. Ops with none show `No tool` plus a reason and are listed in the strip. Fix by disabling them or changing their strategy, e.g. counterbore → helical with the 6 mm endmill. |
| **low-hp** | (1) `Change machine` → (2) in Machine & post type `Spindle power` 0.8, `RPM range` 6000–24000 (or pick the "Small router 0.8 kW" profile). All feeds are recalculated. Inspector power read-outs show "x / 0.8 kW". Any op over the limit is a `Limit` blocker with a fix. |
| **oversize-stock** | (1) `Edit stock` → (2) `Stock shape` = Box: offset from part; `Sides` 5, `Top +Z` 3. The result line confirms "Facing removes 3 mm top; contour clears 5 mm sides". Facing `Total depth` and contour passes update (`Calc`). The simulation shows any leftover in blue. |
| **tabs** | (1) Select op `Contour: outside` → (2) tick `Holding tabs` → (3) `Count` 4, `Width` 3, `Height` 1, `Placement` Auto evenly. The tabs are drawn in the viewport and listed in the job summary. |
| **no-coolant** | (1) `Change coolant` → (2) `Air blast (M7)`. Feeds are recalculated for dry cutting, and the post emits M7 (visible in the preview header and the "Coolant" row of Post options). |
| **adaptive** | (1) Job setup → Machining preferences: `Pocket roughing` = Adaptive → (2) `Max engagement` = 10 %. All pocket ops switch (op rows show "10% eng." and the inspector shows `Job` tags). Per op: `Strategy` = Adaptive, `Radial engagement` 10. |
| **wcs-g55** | (1) `Edit offset` → (2) `Work offset` = G55 → (3) `Origin X` Min X, `Origin Y` Min Y, `Origin Z` Stock top. The triad label in the viewport reads "G55 · origin", and the preview line 6 reads `G55`. |

## 8. Server API (local Rust server, JSON over HTTP, default `http://127.0.0.1:8737`)
All lengths are in mm, angles in degrees, feeds in mm/min. Every mutating call returns the new `rev` plus an affected-ops summary. Long work runs as a job with progress events. The UI must ignore responses whose `rev` is older than the latest it sent.

```
POST /api/jobs                       multipart: file=<step>  | or JSON {sample:"bracket"}
  → 202 {jobId, rev:1, progress:"/api/jobs/{id}/events"}
GET  /api/jobs/{id}/events           SSE: {type:"phase", phase:"reading|features|planning|feeds|verifying|posting", pct}
                                          {type:"rev", rev, state:"planning|ready|error"}  {type:"verify", rev, pct}
GET  /api/jobs/{id}                  → Job (full snapshot, see below)
GET  /api/jobs/{id}/mesh?what=part|stock|fixtures   → binary (glTF/indexed) with face/edge ids
GET  /api/jobs/{id}/toolpaths?ops=1,2 → {ops:[{id, segments: Float32Array b64, kinds:[cut|rapid|lead|plunge], lineMap}]}
GET  /api/jobs/{id}/features         → [{id:"F7", kind:"slot|hole|pocket|face|boss|edge", faces:[...], z, size, dia, depth, tags:["top","outer","hole-edge"]}]
PATCH /api/jobs/{id}/settings        {material?, machine?{profileId?, powerKw?, rpmMin?, rpmMax?, maxFeed?, rigidTap?},
                                      post?, coolant?:"flood|mist|air|off", wcs?:"G55", origin?{x:"min|center|max", y:..., z:"stockTop|partTop|bottom"}|{custom:[x,y,z]},
                                      stock?{mode:"offset|box|cylinder", sides, top, bottom, perSide?},
                                      prefs?{pocketRoughing:"adaptive|offset|zigzag", maxEngagementPct, finishAllowance, cutDirection, autoChamfer, plasticFinish},
                                      tools?{restrict:true, allowed:["T1","T2"], shortestStickout:true}}
  → {rev, changed:{opsRecalculated:27, opsNoTool:["op-6"], cycleTime:{before:964, after:2490}}, job}
PUT  /api/jobs/{id}/fixtures         {vise?{gripDepth:6, jawWidth:150, axis:"X"},
                                      items:[{id:"C1", kind:"clamp|keepout|box", center:[x,y], size:[sx,sy], height|zMin/zMax, appliesTo:"all"|["op-3"]}]}
  → {rev, job}
POST /api/jobs/{id}/ops              {kind, after?:opId, setup, targets:{faces?:[], edges?:[], features?:[], filter?:"allTopFaces|allHoleEdges|allOuterTopEdges"}, params?}
  → {rev, op}
PATCH /api/jobs/{id}/ops/{opId}      {params:{feed:2400, ...}, reset?:["feed"]|"all", enabled?, name?, toolId?}
  → {rev, op}   (invalid values are kept: op.params.feed = {value:1400, source:"override", valid:false, message, suggested:1120})
POST /api/jobs/{id}/ops/{opId}/duplicate → {rev, op}     DELETE /api/jobs/{id}/ops/{opId} → {rev}
POST /api/jobs/{id}/ops/reorder      {setup, order:[opIds]} → {rev}
POST /api/jobs/{id}/suggest          {setup, keepEdited:true} → {rev, diff:{added, removed, changed}}
POST /api/jobs/{id}/setups           {side:"bottom", fixture:"vise"} → {rev, setup}
POST /api/jobs/{id}/verify           {} → 202; result on SSE then GET /verify
GET  /api/jobs/{id}/verify           → {rev, current:true, problems:[{id:1, kind:"collision|gouge|left|limit", severity:"error|warning|note", blocksPost?,
                                        op:"op-8", line:1482, moveIndex, xyz:[0,30,-6], what:"holder", with:"C2", depth:0.31,
                                        fix?{label:"Raise clearance to Z 25", patch:{op:"op-8", params:{clearance:25}}}, accepted:false}],
                                        deviationMesh:"/api/jobs/{id}/verify/stock"}
POST /api/jobs/{id}/verify/problems/{pid}/accept → {rev}
GET  /api/jobs/{id}/sim/frames?from=0&to=N → stock-state deltas for playback (or the client simulates from toolpaths)
GET  /api/posts                      → [{id:"linuxcnc", name:"LinuxCNC", source:"built-in", version, ext:".ngc", optionsSchema:{...}}, ...]
POST /api/jobs/{id}/post             {post:"linuxcnc", programNumber:"O1001", fileName, split:"perSetup|single", options:{comments:true, lineNumbers:false, arcs:true, g28:true}}
  → {rev, files:[{name, lines, url}], sections:[{op:"op-1", startLine:7, endLine:211}], checks:[{id, status:"pass|note|fail|info", text, ack?}], export:{eligible, blockedReasons:[], limitations:[]}}
GET  /api/jobs/{id}/summary.txt      → text/plain (same content as the Job summary panel)
GET/PUT /api/jobs/{id}/file          → job JSON (save/restore all edits)
GET  /api/materials | /api/machines | /api/tools   → libraries for the pickers
POST /api/undo | /api/redo  {jobId}  → {rev, label}
```

**Job snapshot shape (sketch):**
```
{ jobId, rev, file:{name, sha256, size:[120,80,25]}, settings:{...as PATCH...}, fixtures:{...},
  readiness:{state:"ready|blocked|working", blockers:[{kind, text, target:{op?, field?, problem?}}], notes:[...]},
  setups:[{id, name:"Top (vise)", side, time, ops:[{id:"op-2", n:2, kind:"adaptive", name, enabled, edited,
     status:"generated|uncertain|refused|blocked|noTool|planning", reason?, toolId, time,
     targets:{features:["F3","F7"]},
     params:{ <field>: {value, source:"calc|override|job|auto", calc?:value, valid:true, unit} },
     readouts:{chipLoad, surfaceSpeed, mrr, powerKw, powerPct}}]}] }
```
`readiness` is computed by the server. The UI shows it as is, adding only its own in-flight and stale gating. This matches the backend contract: `export.eligible` must be true, and the model must be current, before download is enabled.

## 9. Files
- `mockups/01-workbench.html/.png`: the state right after import, with Op 2 inspector, ready state with a note, and the timeline.
- `mockups/02-inspector.html/.png`: faces selected, context bar, new Flat finish op with Ra/pattern/one-way, an override and an invalid field, NOT READY strip, Job summary text.
- `mockups/03-job-setup.html/.png`: Ti-6Al-4V, 0.8 kW, +5/+3 stock, G55 min/min/top, air blast, adaptive 10%, vise 6 mm grip, 2 clamps, keep-out, carousel-limited tools.
- `mockups/04-simulate.html/.png`: deviation colours, collision, gouge, leftover, problem list with jump/fix, timeline markers.
- `mockups/05-post.html/.png`: post selector (pluggable), options, sectioned preview, checks, download.
