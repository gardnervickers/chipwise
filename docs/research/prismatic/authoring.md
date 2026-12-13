# Authoring the locating plate in Workbench

A fresh browser job started with [plate.step](plate.step) and produced five hand-authored toolpaths. The saved job reopened through the file chooser and posted byte-identical G-code. The trial also reproduced the short 4 mm cutter's incomplete lower-floor finish and corrected it with the 6 mm cutter. This is a representative subset of the [13-operation study](README.md). The other finishing passes and drilling were outside this browser trial, so the posted subset is an intermediate job.

## Setup and toolpaths

The browser ran against the original study's existing Workbench binary on shared NixOS with two Rayon workers and an isolated workspace. All edits used the browser UI. I checked the generated job and NC files and used server event logs for latency.

The STEP opened through **Choose a file**. Selecting **Generic 3-axis mill** created a +Z setup in Aluminum (6061). In **Stock**, I zeroed both sides of X and Y, selected only +Z, and kept 1 mm allowance there. In **Workholding**, I kept the default vise and set **Clearance under stock** to 6 mm. In **WCS**, I selected the lower front-left point of the model box. The posted header confirmed G54, part-bottom Z0, front-left XY0 and 88 × 58 × 19 mm stock. I kept Workbench's Normal replay pitch of 0.3438 mm. The recipe's geometric inspection uses 0.2 mm.

| Applied toolpath | UI geometry and settings | Path time |
| --- | --- | ---: |
| Face stock | T31 25 mm face mill and **Part top** | 0:47 |
| Adaptive Wavefront | T5 8 mm flat, **Setup model**, **Reserve holes**, 15% engagement, 14 mm stepdown, 0.2 mm on walls and floors | 9:51 |
| Adaptive Wavefront 2 | T3 4 mm flat, lower bowl floor and keyway floor in one face set, 15% engagement, 7 mm stepdown, 0.15 mm on walls and floors | 7:10 |
| Flat finish | T4 6 mm flat, lower bowl floor only, outside-in offsets, 2.4 mm stepover, 0.035 mm on walls | 0:46 |
| Finish walls | T4, cylindrical boss face only, 3 mm stepdown | 0:13 |

For targeted roughing I chose **Geometry → Machining area → Add → Faces**, switched to Top, clicked the two floors, then committed **Add face set**. The previous toolpath obscured the selection. **Display → Toolpath** exposed both orange faces. The exported job confirmed face IDs 42 and 33, respectively. Flat finish used face 42 alone. I used Home to restore the isometric view and select the boss cylinder for Finish walls. The saved job confirmed face 43. The wall allowance field displayed 0.04 mm after typing 0.035. The saved value retained 0.035 mm. [Rest geometry](authoring/rest-faces.png) · [Boss selection](authoring/boss-face.png)

## Short tool diagnosis

With T3, 1.6 mm stepover and **Parallel**, the lower floor produced four rows along the front and a 0:28 path. Its row displayed the tool and time. The release summary said **Can post with 3 warnings**. Those warnings concerned vise support, jaw reach and unchecked controller blending. To find the floor problem I expanded **Notes** below them. Several entries said **A cut was left out**. At X26.22, Y19.4, Z6, the text identified the shank or holder meeting incoming stock and offered longer stickout or an earlier facing or roughing cut. Other entries cited cutter entry, and one cited final retract. **Show** appeared on hover and placed a marker on the floor. [Expanded notes](authoring/omissions.png) · [Located omission and four-row path](authoring/short-tool.png)

The tool picker listed 18 mm T3 stickout. The operation calculated 14 mm. Previewing an explicit 18 mm still gave four front rows and a 0:27 path. I discarded that trial, kept the same face, 1.6 mm spacing and Parallel pattern, and changed only the tool to T4. That preview drew rows across the visible floor and took 2:09. The applied T4 outside-in variant drew closed cuts around the boss and took 0:46. The readiness banner continued to report the same three warnings, while Notes fell from 33 to 3. This comparison supports trying a cutter with longer cutting reach. The viewport and notes do not quantify the remaining film on this floor. See the [analytic floor inspection](README.md#final-replay-and-inspection) for the separate full plan. [Applied outside-in path](authoring/long-tool.png)

## Authoring latency and feedback

| Applied change | Server planning | Verification after planning |
| --- | ---: | ---: |
| Add T5 bulk Adaptive | 14.93 s | 1.52 s |
| Add T3 two-face Adaptive | 17.23 s | 1.55 s |
| Add T3 short floor finish | 4.62 s | 0.64 s |
| Change to applied T4 offset floor finish | 0.006 s | <0.01 s |
| Add boss-wall finish | 11.55 s | 1.15 s |

These are single warm-session event intervals. The offset result was already visible in preview when Apply reused the work. Preview started as soon as the necessary inputs existed, including before the allowance edits. The UI showed named planning phases and distinguished previous paths from new paths. Editing stickout on the last operation brought up **Planning 3 of 4**, and the boss-wall draft briefly brought up **Planning 2 of 5**. This shows what the user waited on. The trial did not determine which cache dependencies made predecessors run.

A finish substantially trimmed by the linker looked ordinary in the operation list. A per-operation omitted-pass count with a direct link to its first finding would make the correction easier to discover while preserving release policy. The distinction between catalog stickout, applied stickout and cutting length also mattered here. The first suggested stickout change barely moved the result.

## Save and post

The session took about six minutes and twenty seconds from fresh STEP import through repost after reopening. Save downloaded the authored job. **Open another part → Choose a file** reopened the saved JSON against the STEP already in this workspace. The five operation durations returned. The LinuxCNC post produced five operation headers, a setup sheet and a 702,297-byte NC file. The first post and repost had SHA-256 `d8e3f960909b442412ea928eb1dbcb7618d9769af104c28c64b4ee1d3f9e258e`. The three visible warnings remained. Workholding, release checks and the machining result were evaluated only in software. [Post dialog](authoring/post.png)
