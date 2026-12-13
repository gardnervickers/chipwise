# Editing the locating plate in Workbench

Opened [the saved job](plate.chipwise.json) in a fresh Workbench workspace via the browser file chooser. When Workbench asked for the missing model, chose [the matching STEP](plate.step) in the same picker. It showed all 13 operation names after 0.16 s. The plan revision arrived after 49.8 s with verification still running. The temporary server on NixOS ran at nice 10 with two Rayon workers while other experiments were active. Timings are single observations from Chromium over localhost forwarded to NixOS. The place where the clock turns over is user-visible unless identified as a server observation below.

## Wall before floor

Dragged **Finish keyway walls** to the upper edge of **Finish keyway floor**. The browser moved the wall into slot 4 in 0.42 s and said **Order changed**. The selected lower bowl floor still showed its earlier path with **Previous path · waiting**. The server reported a complete plan at 9.98 s. The keyway wall row then read **No longer cuts · Moved** and **Stock is in the way at the entry**. The floor still generated.

The status pill opened Issues and said **Can post, but 1 toolpath is not in the program**. The keyway wall issue explained that incoming stock stood 1.05 mm above the tool tip at the entry. The open job also had a vise warning about a 3 mm grip and jaws reaching the finished envelope. This was a simulated workholding check. The toolbar's undo action was named **Undo Reorder operations**. A click restored the row order in 0.14 s and the server reported the original plan in 0.41 s, with verification still checking. Reordering takes effect immediately and can be undone. Parameter edits open a pending preview with **Apply** and **Discard**.

![Verified issues after dragging keyway walls before the floor](iteration-reorder-issues.png)

## Lead and start point

Select **Finish keyway walls → Linking**. This exposes lead-in radius, sweep, straight length, perpendicular line, vertical radius and finishing overlap. **Different lead out** opens the corresponding exit controls. The **Start point** field is at the bottom. Use its crosshair and the view cube's top view to pick a point on a model edge. The click on the keyway side read back as **Edge 29, 40% along**, and the selected operation showed **New path · simulating** by the next read roughly 0.8 s later. The browser request confirms the edge fraction was 0.3971. It does not establish where every axial pass entered.

Changed the 1 mm lead-in radius to 0.8 mm, entered a 60° sweep and enabled a different lead out. The new exit fields appeared and the verification/timing area briefly showed 0:16 → 0:15 for this operation. The setup still needed simulation to check downstream changes. A field label and a combined toolpath are visible together, but the screen does not give a numeric readback for the constructed lead or seam on each individual pass. Discard returned to the base job before the floor test.

![Keyway wall preview with linked start point and separate lead-out controls](iteration-lead-preview.png)

## Floor pattern and stepover

Select **Finish lower bowl floor → Passes**. Workbench exposes **Surface finish Ra**, **Stepover**, **Pattern**, **Pass angle**, **Cut direction** and floor/wall allowance. The saved operation starts at 2.4 mm stepover with **Offset, outside in**. The pattern menu also offers parallel, zig-zag and offset inside out. The pass angle has an edge crosshair and direct numeric entry. The field is visible in the offset configuration too. The screen does not explain how pass angle interacts with the selected pattern.

Entered 1.8 mm stepover, switched to zig-zag and entered a 25° pass angle. The first edit opened the **Preview** bar almost immediately. With the fields changed in quick succession, the network trace showed HTTP 409 responses, followed by all three values in the applied revision. The rows and preview can move ahead of the full simulation. Wait for the path and the verification result when comparing alternatives. This run assessed the appearance of the passes. It did not measure machined roughness or independently check stock left for the alternate floor finish.

**Apply** committed the group of edits. The applied revision took 23.6 s to finish planning in the run, timed from when the preview bar closed. The checker kept running after that. **Save the job** downloaded a new `plate.chipwise.json`. The file was 164,594 bytes and Workbench reopened it via **Open another part** without asking for a separate STEP. The passes panel read back all three edits. The reopened job had all 13 generated operations, and the verified Issues list showed the vise warning. The lower bowl operation's displayed time moved from 1:09 to 1:54 and the job timeline ended at 44:07.

Choose **Operation** on the timeline with the lower bowl floor selected. Play or scrub to inspect the selected path. **Display → By thickness** overlays simulated stock and a millimetre scale. The top view makes the diagonal raster obvious. Its projection also draws motion over the boss silhouette, so the top view by itself is ambiguous about where the tool is cutting. The operation timeline distinguishes cutting and rapid motion. A rotated view helps inspect their heights.

![Reopened zig-zag floor edit with operation playback and stock thickness](iteration-floor-replay.png)

## Surface finish target

Tried **Surface finish Ra** at 1.6 µm on the zig-zag floor in a separate preview. The field retained 1.6 and the 1.8 mm stepover stayed pinned. Both fields showed reset icons. The path time still read 1:54 while the preview loaded. There was no visible indication in the Passes panel of what the roughness target controlled or whether it was achievable. Stepover's reset tooltip said **Back to 3.6 mm**, the same value it advertised before the target was entered.

Resetting stepover kept Ra at 1.6 µm and returned spacing to 3.6 mm. The floor time changed to 1:15 and the job to 43:27. This demonstrates the visible effect of resetting the manual spacing. The two runs provide no visible evidence that this target changed the stepover. Discarded the Ra preview after the comparison.

![Surface finish target beside the still-pinned stepover](iteration-ra-pinned.png)

Pattern, pass angle and stepover are independent controls a machinist can compare directly. The path, elapsed simulation state and time deltas make those alternatives tangible. The target box needs the same feedback about which resolved setting it controls and which manual overrides take precedence. The start-point picker would benefit from a marker on the actual linked entry beside the picked model edge. The reorder workflow already identifies a concrete consequence, but safety and coverage decisions depend on noticing that the top-level wording still permits posting with an omitted operation.
