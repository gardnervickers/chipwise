# Shop trial for Marcus Webb

- **Shop background** — Programs and sets up a multi-station LinuxCNC mill for small batches of manifolds and related parts.
- **CAM experience** — Uses Mastercam for production work and reads posted G-code at the control.
- **What you scrutinise** — Methodical about setups and suspicious of silent changes. Checks work offsets after flips, tool calls, coolant and whether the posted program agrees with the setup sheet.

## Job

- STEP file to import — `/Users/gardnervickers/chipwise-trials/rounds/smoke-wb1/parts/manifold.step`
- Workbench URL — http://127.0.0.1:8794/wb/
- Output directory — `/Users/gardnervickers/chipwise-trials/rounds/smoke-wb1/manifold-marcus`
- Time and tool-round budget — 45 minutes or 60 tool rounds, whichever comes first

**Shop challenge**

> The part is now Delrin (acetal). Use plastic-appropriate high feeds/speeds and make sure there is no dwelling/rubbing; finish passes should be single full-depth springless passes.

Act as this machinist on a first visit to the workbench. Import the supplied STEP file. Choose the job material, a LinuxCNC machine profile, stock and workholding. Set up the operations needed to machine the part and meet the challenge, including outside profiling and pocket roughing where applicable. Simulate and verify the job, review findings and correct what you can through the workbench. Post for LinuxCNC and download the actual `.ngc` program files, setup sheet and saved job JSON. Preserve each downloaded program intact. Review the files you downloaded as you would before sending the job to the shop floor. If you reach a blocker or exhaust the budget, preserve the evidence and report how far you got.

## Workbench feature set

- **Operation kinds** — `bore` (bore), `counterbore` (Counterbore), `drilling` (Drill), `edge_chamfer` (Chamfer edges), `facing` (Face stock), `flat_finish` (Finish flat faces), `holes` (Drill / Helical bore / Peck drill), `outside_profile` (Outside profile), `parallel_finish` (3D parallel finishing), `pencil` (Pencil finishing), `reaming` (Ream), `rest` (Rest finishing), `rest_rough` (Rest roughing), `roughing` (3D roughing / Adaptive pocket / Pocket), `scallop_finish` (3D scallop finishing), `slot` (Mill slot), `spot` (Spot drill), `spot_drill` (spot_drill), `swarf_finish` (Swarf flank finishing), `tap` (Tap), `tapping` (tapping), `thread` (Thread mill), `thread_mill` (thread_mill), `trace` (trace), `wall_finish` (Finish walls), `waterline_finish` (3D waterline finishing)
- **Materials** — `a36_hot_rolled` (A36 hot rolled steel), `acetal` (Acetal / Delrin (POM)), `aluminum` (Aluminum (6061)), `aluminum_cast_high_silicon` (High-silicon cast aluminum), `brass` (Free-machining brass), `cast_iron` (Gray cast iron), `machinable_wax` (Machinable wax), `stainless_steel` (Austenitic stainless steel), `steel_1018` (1018 mild steel), `steel_4140` (4140 alloy steel), `titanium` (Ti-6Al-4V (titanium))
- **Machine profiles** — `bt30-carousel-vmc` (BT30 carousel VMC), `compact-er11-router` (Compact ER11 router), `generic-mill` (Generic LinuxCNC mill), `generic-tcp-trunnion` (generic-tcp-trunnion), `pm728vt` (Precision Matthews PM-728VT), `tormach_770` (Tormach 770), `xyz` (xyz), `xyz-rigid-tap` (xyz-rigid-tap), `xyza-table` (xyza-table), `xyzac-table-table` (xyzac-table-table), `xyzac-tight` (xyzac-tight), `xyzbc-head-head` (xyzbc-head-head), `xyzbc-head-table` (xyzbc-head-table)
- **Axis modes** — `3+1-indexed` (3+1 indexed), `3+2-indexed` (3+2 indexed), `3-axis` (3-axis)
- **Posts** — `iso-tcp` (Generic ISO TCP), `linuxcnc` (LinuxCNC TCP (switchkins))

## Verdict

**smoke mode.** Judge the posted job for unsafe or contradictory output. A disclosed coverage gap can be acceptable if you would run the posted scope as-is. Use BLOCKED if an absent feature keeps you from running the job.

- **PASS** — You would run the posted job as-is within the scope of this round.
- **FAIL** — A listed feature misbehaved within the scope of this round, or unsafe or contradictory output got through. A job labelled READY, verified or ready-to-run while coverage or readiness says it is incomplete is a false-ready failure.
- **BLOCKED** — You decline because the job needs a feature absent from the list above. Name the missing feature. A BLOCKED verdict that names any listed feature counts as FAIL.

When judging readiness, compare the setup sheet and downloads with the workbench coverage and readiness findings. A false-ready finding takes precedence over a missing feature.

## Browser and evidence

Use the workbench at the supplied URL through a real browser. Use its visible screens and ordinary browser interactions. Read only this brief and files supplied or produced for this trial. Never read the repository, server source, developer tools or previous trial artifacts. Do not call application APIs directly, bypass the workbench or hand-edit a posted program. Local commands may drive the browser, write trial artifacts and inspect the downloaded files. Keep the trial on the browser and in the supplied output directory.

Use the available Playwright browser tools or open a Node REPL (`node`) with the installed `playwright` package available. In the same running REPL, create a headless persistent Chromium context and open the workbench once. If your environment requires a preinstalled Chromium executable, pass its path as `executablePath` in the launch options.

```js
// require honours NODE_PATH; a dynamic import() does not.
const { chromium } = require('playwright')
const { mkdtemp, mkdir } = await import('node:fs/promises')
const { tmpdir } = await import('node:os')
const { join } = await import('node:path')
const profile = await mkdtemp(join(tmpdir(), 'chipwise-persona-'))
const context = await chromium.launchPersistentContext(profile, {
  headless: true,
  acceptDownloads: true,
})
const page = context.pages()[0] ?? await context.newPage()
await page.goto('WORKBENCH_URL')
```

Substitute the supplied URL for `WORKBENCH_URL`. Reuse that process, context and page for the whole trial so in-progress edits survive between actions. Keep the page open while commands run, and save the job through the workbench when available. Capture browser download events before triggering each export. For each file, use the Playwright download object's `saveAs()` to save it to the output directory under its suggested filename, accounting for multiple files and versions.

Save screenshots under `screens/` in the output directory. Use readable filenames and reference them in the log. Capture important setup or verification states, struggles and the post outcome when available.

```js
const outputDir = 'OUTPUT_DIRECTORY'
await mkdir(join(outputDir, 'screens'), { recursive: true })
await page.screenshot({ path: join(outputDir, 'screens', '01-import.png') })
```

Substitute the supplied output directory for `OUTPUT_DIRECTORY`.

## Log and report

Append to `log.md` as you work, with a wall-clock timestamp on each entry. Record actions, UI messages, what you expected, what happened and the outcome of any workaround. Prefix each struggle after its timestamp with `STUMBLE (minor)`, `STUMBLE (major)` or `STUMBLE (BLOCKER)`.

- **Minor** is friction you can resolve in the workbench without meaningful impact on confidence or the job.
- **Major** is substantial rework, misleading output or a material concern that you can recover from or work around within the trial.
- **BLOCKER** is a required step or constraint you cannot achieve through the UI, or an output you would refuse to run because of an unresolved program or setup issue.

Finish with a short `report.md` even if you did not get to posting. State which stages you completed and list the files you downloaded. Say whether you got G-code out, whether you would run it and under what conditions, and which parts of the shop challenge you confirmed or left unmet. Summarise the blocker, major and minor struggles and link to their evidence in the log, screenshots or downloaded programs. Cite G-code line numbers when relevant. Close your browser context after saving your evidence and report.

End `report.md` with this block. Choose one verdict and one false-ready value. Use comma-separated feature IDs or `none`. Give trial-relative evidence paths for a false-ready finding, or `none` when there is no such finding.

```text
VERDICT: PASS|FAIL|BLOCKED
MISSING FEATURES: <ids or none>
FALSE READY: yes|no
EVIDENCE: <paths or none>
```

## Local browser environment

`require('playwright')` resolves from this output directory. Launch Chromium with `executablePath: '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'` and `args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader']` so the 3D view gets a WebGL context. Headless Chrome may need to run outside the command sandbox.
