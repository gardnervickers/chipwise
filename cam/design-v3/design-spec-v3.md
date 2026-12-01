# Chipwise CAM workbench

This document records the earlier four-step workbench and its screenshots. The current workbench places simulation, playback and focused findings in Toolpaths. Readiness details holds job-wide verification. See the [workbench README](../web-next/README.md).

Opening a STEP file lands on its suggested toolpaths. The selected cut occupies the centre of the window. Job-wide constraints live in Job setup, geometric verification lives in Simulate, and Post presents the program the operator can download.

## Screens from the Rust server

All captures are 1600 × 1000. The baseline used commit `5b5acc2`. Its Bracket screen devoted the top of the operation list to eight job settings and the bottom of every screen to a timeline. In the redesign the list starts with operations, and playback controls appear when reviewing the simulation.

| Screen | Bracket before | Manifold before | Mold before | Bracket after |
| --- | --- | --- | --- | --- |
| Toolpaths | [Open](screens/before/bracket-toolpaths.png) | [Open](screens/before/manifold-toolpaths.png) | [Open](screens/before/mold-toolpaths.png) | [Selected finishing pass](screens/toolpaths.png) |
| Job setup | [Open](screens/before/bracket-setup.png) | [Open](screens/before/manifold-setup.png) | [Open](screens/before/mold-setup.png) | [Fixtures open](screens/job-setup.png) |
| Simulate | [Open](screens/before/bracket-simulate.png) | [Open](screens/before/manifold-simulate.png) | [Open](screens/before/mold-simulate.png) | [Playback in progress](screens/simulate.png) |
| Post | [Open](screens/before/bracket-post.png) | [Open](screens/before/manifold-post.png) | [Open](screens/before/mold-post.png) | [LinuxCNC export](screens/post.png) |

The [original file picker](screens/before/welcome.png) shows the empty-state chrome that previously surrounded import. The new picker shows the product name, a file action, drag-and-drop instructions, and the three sample buttons.

## Frame and navigation

The header identifies the file, centres four direct workflow destinations, and puts Open, Save, Undo, Redo, job summary and log in **Job menu**. The active destination has a filled background and `aria-current="step"`. Each destination remains available while reviewing a job. The download button is on Post.

The readiness line reports planning, verification, blockers or readiness in words. During verification it shows the percentage reported for the current revision. At 100% it shows that the results are loading until the verified snapshot arrives. A settled job shows the number of blockers, notes, or verified operations. **Readiness details** opens a side drawer with the server’s explanations, targets, and available fixes. **Show** goes to the operation, setting or simulation location. A note with multiple targets opens a chooser. Connection failures replace the drawer action with **Retry now**.

| Screen | Default-visible content | Disclosure |
| --- | --- | --- |
| **Toolpaths** | Operation count and total time, setup groups, two-line operation rows, the selected cut, geometry summary, tool, up to three strategy fields, spindle and feed. | **Operation actions** groups move, duplicate, enable/disable and delete. Each setup’s **Actions** includes re-suggest and add setup. **More parameters** contains naming, containment, additional strategy fields, overrides, linking and calculation details. |
| **Job setup** | Model with stock, fixtures and work origin. Eight section titles with summaries show current job settings. | Opening one section closes the previous one. A direct setting link opens its section. Fixture rows expand for applicability, names and depth ranges. Coordinates can be typed or picked. |
| **Simulate** | Model, verification revision, a short list grouped by finding kind, and one transport along the bottom. Each group shows a location count, status and jump action. | Open a group to inspect coordinates, affected operations, fixes and available acceptance actions. **Verification settings** holds tolerance, colouring and re-verification. **Playback details** holds move telemetry, G-code line and operation jumps. |
| **Post** | Program name, postprocessor, line count, setup/operation/tool counts, work offset, Download and setup sheets. | **Program preview** opens search, section navigation, copy and code. **Postprocessor & options** includes plugin-specific fields. **Export checks** contains the individual checks, limitations and acknowledgements. Multiple outputs have individual download controls. |

### Editing and recovery

- Geometry, Layers and View open labelled controls over the model. The geometry checklist supports selection without a canvas pick. Selection-specific operations appear after a pick or checklist selection. Layers includes the path colour key and the dashed-rapid explanation when those layers are on.
- Toolpaths initially shows the part and selected operation. The inspector chooses fields by operation kind and server capabilities. A finishing operation can show Ra, stepover and pattern. A drilling operation prioritises cycle and depth. An unset optional target stays editable.
- Calculated and inherited values use ordinary field styling. An override exposes an edited marker or reset control. Invalid values retain their server message, suggested correction and original input. An invalid advanced field opens the disclosure, and a readiness link reveals its target before focusing it.
- The carousel checklist supports search and bulk selection across the library. Checking several tools updates the displayed choices immediately. A 450 ms pause sends the combined restriction and allowed IDs. Pending work gates verification, saving and download.
- **Accept this note** identifies one verification item. **Accept stock for this setup** names the setup and gives the total covered regions and cells. Both actions require confirmation. Verification, save and reload preserve the decision for matching evidence. If the checked stock changes, the finding explains why it needs review again.
- **Post anyway…** identifies the remaining-stock blocker and asks for confirmation for the current generated output. The review stays open. Setup sheets remain available on settled, blocked jobs and carry their readiness status.
- The active browser tab remembers the server job ID, selected step and operation, sample identity when available, and post options. Reload fetches that job and reconnects its event stream. A missing job returns the operator to the file picker. Save job remains available for a portable copy.

### Transport integration

Play/Pause, previous/next move, Program position, Move and Speed share one row below the model. Program position scrubs from zero to the total programmed **time in seconds**, including positions between motion endpoints. The readout shows elapsed and total time. Move accepts a **one-based motion number** and seeks to that motion’s endpoint. Scrubbing or stepping pauses playback. Speed offers 1×, 2×, 5×, 10×, 25×, 50× and 100×.

The animation frame clock advances the playhead along each motion at its programmed rate. The tool follows straight lines, arcs and helices continuously. Stock removal applies incremental cutter sweeps to affected heightfield cells. Seeking backwards restores a checkpoint and replays the remaining sweeps. Display controls the simulated stock, tool and trail. Layers controls static geometry and path overlays.

## Visual tokens

| Token | Value and use |
| --- | --- |
| Surfaces | `#191c1e` header, `#202427` panels, `#2a2f32` raised controls. The pale grey-green model field separates geometry from the controls. Its 22 px dot pitch is a screen-space background. |
| Text | `#eef1ef` primary, `#b3bcbb` secondary. Use Inter or the local system sans. Times, coordinates and numeric fields use local monospace fonts. The UI works offline. |
| Accent | `#95dccb` for primary action and focus, `#a6e4d5` for action text, `#2c4641` for selection. Toolpath and deviation colours retain their machining meanings. |
| Status | State words accompany status symbols. Muted amber and red are reserved for attention and invalid states. Operation status is part of the row’s accessible name. |
| Spacing | 60 px app header, 39 px readiness line, 16–24 px panel insets, 6 px control corners, subtle `#343a3d` dividers. At narrow widths the model, operation list and inspector stack. |
| Precision | Display spindle rpm and linear feed as integers. Display millimetres to at most two decimal places. Preserve the underlying snapshot and post precision. |

## Shop challenge routes

The routes below use controls in the workbench. Their machining outcomes still depend on the selected part, native planner, available tools and export verification. The [trial catalog](../acceptance/challenges.json) defines the challenges and the [acceptance checker](../acceptance/README.md) describes the program evidence for each.

| Challenge | Route |
| --- | --- |
| `material-ti` | Job setup → Material → Ti-6Al-4V and shortest reaching stickout. Open Coolant to select Flood if needed. |
| `material-delrin` | Job setup → Material → Delrin. Machining preferences exposes the single full-depth, springless finish setting. Open a drilling operation’s More parameters to inspect dwell. |
| `finish-ra` | Toolpaths → Geometry → Choose geometry → All top faces → select → Finish pass. Set Ra to 0.8 µm. More parameters exposes cut direction and the roughing allowance link. |
| `finish-pattern` | Select the flat finish. Set Pattern to Parallel. Under More parameters, set Pass angle to 0° and Linking to One-way. |
| `chamfers` | Add operation → Chamfer/deburr. Choose the chamfer tool, enter 0.5 mm and 45°, then use More parameters to target the outer profile and hole edges. |
| `exclude-region` | Job setup → Fixtures & keep-out → Keep-out at part corner. Choose −X−Y, 20 × 20 mm, all depths. |
| `clamps` | Fixtures & keep-out → Clamp twice. Enter both centres, 25 × 15 mm footprints and 20 mm heights in the table. |
| `vise-low-grip` | Fixtures & keep-out → grip 6 mm, jaws 150 mm, axis X. Check the displayed Z limit. |
| `tool-limit` | Carousel tools → Use only checked tools → Select none, then check the five cutters. The section summary gives the count. |
| `low-hp` | Machine & post → spindle power 0.8 kW, minimum 6000 rpm, maximum 24000 rpm. Inspect an operation’s power under More parameters. |
| `oversize-stock` | Stock → box offset from part → 5 mm sides and 3 mm top. Open Simulate to inspect remaining stock. |
| `tabs` | Select the outside contour → More parameters → Holding tabs. Enter four tabs, width 3 mm, height 1 mm and automatic placement. |
| `no-coolant` | Coolant → Air blast (M7). Post → Program preview can search for M7. |
| `adaptive` | Machining preferences → Pocket roughing → Adaptive, Max engagement 10%. Open an affected roughing operation to inspect its parameters. |
| `wcs-g55` | Work offset & origin → G55, Min X, Min Y, Stock top. Check the viewport caption or posted coordinates. |

## Browser evidence

The Bracket Toolpaths capture shows operation 3, Finish top face Z-1, with its selected path. Job setup has only Fixtures & keep-out open. The simulation capture shows the program advancing at 10× after a seek to the middle of the cut, with elapsed time, move number and Pause visible. The Post capture shows the verified 4,522-line LinuxCNC program and its download action.

The native smoke changes Bracket to titanium, adds a corner keep-out, follows the resulting readiness blocker to Simulate, confirms the checked stock review, reloads the edited job, verifies it again and downloads its program. The extended mock also exercises an invalid override and reset, a carousel edit burst, grouped findings, cancellation of an acceptance, plugin options and saved-job import. A separate native Bracket walkthrough checked the controls for all 15 catalog routes, including Delrin's inherited G81 cycle and zero-second dwell.

## Runtime contract

Jobs, toolpaths, geometry, verification, history and exports continue through the existing Rust endpoints. The Rust static asset table embeds the four screen-specific stylesheets alongside the common web assets. The browser requests a new post when the job revision or its post options change. The source [API contract](../API.md) and the [v2 reference](../design/design-spec.md) describe the wire format and machining workflows.

### Playback implementation

| Component | Responsibility |
| --- | --- |
| `api.js` and `workbench.js` | Read per-motion toolpath data and build the timeline. Retain the display-segment mapping used by verification findings. |
| `views.js` and `simulate.css` | Render the single transport on Simulate, including the time range and one-based Move field. Playback details exposes operation jumps and telemetry. |
| `app.js` | Route `play`, `move`, `lane`, `scrub`, `move-number` and `speed` to the animation and seek handlers. Update control values in place while playing or dragging. |
| `simulation.js` and `viewport.js` | Compute motion durations, interpolate the cutter position for each animation frame and sweep the local stock model. Upload only dirty stock tiles. |

The playback benchmark drives a dense Manifold program in Chromium at 1× and 100×. At 100× it reports the median (p50) and 95th percentile (p95) interval in milliseconds between displayed playback frames, plus the p95 CPU time spent inside a frame. It compares advanced program time with elapsed animation time to report the effective speed multiplier. Renderer and workload accompany these measurements. The benchmark also checks interpolated positions, partial stock updates, time scrubbing, endpoint stepping and camera stability. [Playback benchmark](../web-next/tests/playback-perf.mjs)
