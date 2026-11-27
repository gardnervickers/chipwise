# Chipwise setup sheet — design spec (v1)

Status: design for implementation by Codex. Normative mockup: `setup-sheet.html` (open it, print-preview it in Chromium at Letter and A4) and `setup-sheet.txt` (the plain-text twin). PNGs are for quick reference only. The mockup's data is the **manifold** sample with two setups; every number on it is an example, every rule below is how to derive it.

## 0. Who reads it and what for
1. **The machinist at the machine**, on paper, often a mono laser printer. They need, in order: is this safe to run, what to load, how to hold it, where zero is, what will happen, and how to flip it. Big, unambiguous, tickable.
2. **The programmer**, checking the job before release, on screen.
3. **Test agents**, which read the text version (or the HTML as text). So every fact on the sheet is text, never only a drawing or a colour.

Principles (same as the app): state is words, colour only reinforces; every value says its unit or the column says it; nothing is hover-only; the sheet works with no JavaScript, no network and no web fonts.

## 1. Outputs
One intermediate model, three renderings:
- `SheetModel` (JSON, `setup-sheet.json`): every derived value below, already formatted where formatting is a rule (times, signs). Renderers do no CAM logic.
- `setup-sheet.html`: self-contained HTML (inline CSS + inline SVG, no scripts except the screen-only Print button `onclick="print()"`).
- `setup-sheet.txt`: ASCII only (no `×`, `°`, `−`, `Ø`: use `x`, ` deg`, `-`, `D`), ≤ 110 columns, same sections and order as the HTML.

## 2. Page structure
- **Page 1 · Job overview**: header (kicker "Setup sheet", part name = file stem, sub line `file · part X × Y × Z mm · n setups · total time`; right: Programs, Job rev, Model sha256 shortened `first4…last4`, Generated), **status box**, **facts grid** (Material, Machine with kW and rpm range, Post with ext and split mode, Coolant with M-code, Stock with the offsets that made it, Stock blank = minimum blank size, Cycle time incl. tool changes, Tools count + numbers), **Run order** table, **Tools to load** table, **Checks and notes** list.
- **One page per setup** (`break-before: page`): black **setup bar** (`Setup n/N`, setup name, file · program · WCS · op count · time), then `twocol`: left **figure** (top view + front view SVG, caption), right **stack** = steps box (setup 1: "Before you start"; later setups: same box, titled "Flip from setup k" when the side changes, otherwise "Re-fixture from setup k") then **Holding and origin** box. Then **Operations** table. The last page ends with the **sign-off** row (Programmed by, Set up by, First part checked, Date).
- A screen-only sticky toolbar: title, Print, "Download as text" (link to the `.txt` sibling, when served).
- Print: `@page { size:auto; margin:12mm 12mm 14mm }`, footer in `@page` margin boxes (`part · first program · rev` left, `Page n of N` right); the screen shows the same footer inside each `.page`. Content width 186 mm fits Letter and A4. **The `@media print` block must be the last rule block in the CSS** (it overrides screen rules; this was a real bug in the mockup). Tables may break across pages (`tr` never does; `thead` repeats); boxes, figures, status and facts never break.
- Fit target, verified with Chromium PDF: the manifold mockup prints as exactly 3 pages on both Letter and A4. A setup with ≤ 14 ops must fit one page.

## 3. Data sources
Inputs (all optional except `job`; missing data renders as `—` and never fails):
- `job`: the job snapshot of design-spec §8 (`GET /api/jobs/{id}` or the job file `GET /api/jobs/{id}/file`).
- `post`: the response of `POST /api/jobs/{id}/post` (files, sections, checks, export).
- `verify`: `GET /api/jobs/{id}/verify` (problems, accepted flags).
- `tools`: `GET /api/tools` (library: number, description, kind, dia, flutes, fluteLen, oal, holder, stickout).
- `machines`, `materials`: libraries for display names when the job holds only ids.
- `generatedAt`: injected (tests pass a fixed time).

Deserialisation must be lenient: unknown fields ignored, every field defaulted, a param may be `{value, source, calc, valid, unit, …}` **or** a bare number/string. Phase 2A is still landing; where its real shape differs from §8, adapt in one module (`input.rs`) and keep the rest of the crate on the model.

## 4. Derivation rules
**Status box** (the first thing read):
- `READY TO RUN` (green word, black frame): `readiness.state == "ready"`, `post.export.eligible`, and `post.rev == job.rev` (and verify current, if given). Sentence: verification summary + count of notes/accepted.
- `NOT READY — DO NOT RUN` (red word, red frame, light red diagonal hatch): any blocker, ineligible export, failing check or unaccepted error problem. List each blocker as a sentence (from `readiness.blockers[].text`, `export.blockedReasons`, failed checks).
- `DRAFT — NOT POSTED` (grey): no `post`, or `post.rev < job.rev`. Line ranges and file sizes show `—`; file names are predicted from the job (`<stem>_setup<n><ext>`).
The status word repeats in the page footer of every page when not READY, so a loose setup page can't be mistaken.

**Times**: seconds → `m:ss`, `h:mm:ss` from one hour. Setup time = sum of enabled op times + tool changes × machine tool-change time (default 8 s; say "incl. n tool changes × 8 s"). Tool changes counted per setup in program order (first tool load counts).

**Run order**: one row per setup in order: n, side (`Top`, `Bottom (flip about X)`, …), holding (`Vise, grip 6 mm` + `, soft jaws` when the setup is on finished faces + `, 2 clamps`), WCS + origin words (below), file + `program · n lines`, op count, time; footer totals.

**Origin words**: x `min|center|max` → `left face|centre|right face` of `stock|part`; y → `front face|centre|back face`; z `stockTop|partTop|bottom` → `top of stock|top of part|bottom of stock`; custom → `X.. Y.. Z.. from <reference>`. The short form in run order: `stock front-left, Z0 stock top`. When z origin is `partTop`, add "Stock top is Z +2.0" so nobody faces into the part.

**Tools to load**: union of tools of enabled ops across setups, sorted by number. Columns: tick box, `Tn`, description, Ø, flute length, **min stickout** = max over its ops of the op's stickout param (else the tool's library stickout), holder, "Used in" `setup: op numbers` joined by ` · `. A note row when L/D = stickout/Ø > 4 ("Long reach, L/D 6.5." + any feed reduction the op reports). Drills, taps and spot drills may show `—` for flute length. Footnote explains "Used in" and that H = tool number.

**Checks and notes**: in this order: post checks (`Pass`/`Note`/`Fail`/`Info` tags), readiness notes, accepted verify problems (`Accepted`, with the op as `setup n, op m`), unaccepted notes. One sentence each.

**Setup steps box** — generated sentences, tickable, numbered:
- Setup 1: load the tools of this setup ("at the stickouts on page 1"); clamp the blank `side` up with the holding words (`bottom 6 mm in the jaws, on parallels`); set WCS with the origin words; coolant on; "Run O#### with single block for the first tool."
- Setup k>1 with a different side: remove + deburr, "the finished <prev side> face goes <down|toward …>"; the **flip rule** from (prev side, side, vise axis): top↔bottom with jaws along X → "Flip about X: left end stays left, back edge comes to the front"; jaws along Y → flip about Y ("front stays front, left end goes right"); side faces → "Rotate 90° …" sentence from the rotation that maps the new side up. Then holding (soft jaws when gripping finished faces), set WCS (and which faces are finished), and a **check** with a number the machinist can measure: Z0 height above the jaw tops = stock height now − grip, and the final thickness.
- Same side, new fixture: "Re-fixture" with the same structure minus the flip.

**Holding and origin box** (`dl`): Work offset (big mono), Touch off (three lines X0/Y0/Z0 with face words), Stock (setup 1) or Size now (later setups: part bbox + remaining stock), Vise (jaw axis, width, grip; "stock stands H mm proud"), Clamps (`C1 ctr(0,-42) 25×15 h20` or `None`), Keep-outs (`K1 datum pad X 0–20 Y 0–20`, in this setup's WCS), Clearance (`Z 25.0 · retract Z 3.0`), Deepest cut (min Z over the setup's ops, with which op; for through-drills add a parallels warning with the X range to keep clear).

**Operations table**: columns `#`, Operation (name + faint strategy hint), Tool, S rpm, F, ap / ae, Z bottom, Lines, Time; footer `Setup n total · k tool changes` + time. Rules:
- Strategy hint from params: pattern + angle + linking + direction, engagement %, Ra, cycle (`peck Q2 (G83)`, `rigid (G33.1)`), "to grip limit".
- Override: value purple + `*`; a note row tagged `Override` says the calculated value. An invalid value never appears on a READY sheet (it's a blocker); on a NOT READY sheet it's tagged `Invalid` with the message.
- Note rows (tag + sentence) for: override, op `status` uncertain/noTool/refused/blocked (`reason`), op notes from readouts (long reach, power > 85 %), accepted problems on that op.
- Disabled ops are left out of the table and listed under it: "Not run (disabled): 7 Counterbore."
- Lines from `post.sections` (`startLine–endLine`), `—` when not posted.
- Numbers: rpm and feed as integers with no thousands separator (as typed on a control); lengths 1 decimal; Z with a real minus sign (U+2212) in HTML and `-` in text; `—` for not applicable.

## 5. The drawing (SVG built in Rust, no libraries)
Two views per setup, to scale, `viewBox` 400 wide; text in the SVG is also in the `aria-label` as a sentence.
- **Top view, looking down −Z**: vise jaws hatched (45° pattern), width = `jawWidth`, along the vise axis, labelled `fixed jaw`/`moving jaw` (or `soft jaw`); stock dashed rectangle with grey fill; part solid (bbox outline for now; hole circles and pocket outlines from `/features` when given); clamps as solid boxes labelled `C1`; keep-outs red-outlined hatch labelled `K1`; earlier-setup features now underneath as dotted outlines. Origin marker: quartered circle (two black quadrants) at the origin, `X+`/`Y+` arrows 25 mm long, leader + label `G54 X0 Y0`. Overall dimensions on top and right (`stock 104`, `stock 74`; `part` on later setups). `FRONT · OPERATOR SIDE` under the drawing.
- **Front view, looking +Y**: `Z0 …` line across with the reference words, `part top Z −2.0` when they differ, stock dashed and part solid, parallels, the jaw hatched with `grip 6.0`, and a red dashed **lowest side cut** line with its Z (vise setups), plus a one-line sentence under it (`on parallels · stock stands 38.0 proud of the jaws`).
- Scale: fit the larger of stock and jaw extents into the box, same scale for both views; caption says "Drawn to scale" only when the scale is exactly 1:1 / 1:2 at print size, else omit the claim.
- Clamp heights draw on the front view as boxes above the stock top with `h20`.

## 6. HTML/CSS contract
Copy the mockup's CSS (tokens: `--ink --ink-2 --ink-3 --rule --fill --bad --warn --ok --ovr`, fonts IBM Plex → system fallbacks) and class names: `.page .head .status(.ok|.bad|.draft) .facts .sec .box(.flip) .steps(.cols) .twocol .stack .setup-bar .kv .tag(.ok|.note|.bad|.info|.ovr) .chk .tn .ovr .signoff .screen-only`. Semantics: one `<article class="page">` per page with `aria-labelledby`, real `<table>` with `<thead>/<tfoot>`, `role="status"` on the status box, checkboxes as `<span class="chk" role="img" aria-label="not ticked">`. Stable ids: `#sheet-status`, `#overview`, `#setup-1…`, `#tools`, `#checks`.

## 7. Text twin
Mirror `setup-sheet.txt`: same sections, upper-case headings, `[ ]` tick boxes, fixed-width columns, `=====` between setups, `*` for overrides with the note on the next line indented. This is what `Download setup sheet (text)` in the Post step serves, and what agents read.
