# How other CAM systems handle selection, limits, orientation and errors

Historical comparison for geometry selection. The descriptions are paraphrases. Links marked *(excerpt)* were
seen only as search excerpts, because the site refused the page or required a login; treat those as weaker.
Unmarked links were opened.

## Containment

| Product | What it does |
|---|---|
| Fusion | Boundary source (none, box, silhouette, picked chains) plus Inside / Center / Outside and an offset. Positive offset is outward, except with Inside, where it is inward. A separate option bounds the contact point rather than the centre. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDEA850013-D826-408E-B076-C613834A77F3.htm) |
| Mastercam | Inside / Center / Outside, positive offset outward. Finishing passes are trimmed but links may leave the boundary; crossing chains are an error. [2018 notes](https://www.mastercam.dk/2018/hsm-performance-pack/toolpath-control-with-boundaries/). Separate tip-or-contact choice. [camInstructor](https://blog.caminstructor.com/mastercam-3d-toolpath-control) |
| PowerMill | Tool centre or tool periphery; keep inside or keep outside; Z limits typed or picked. [Autodesk](https://help.autodesk.com/cloudhelp/2019/ENU/PWRM-ReferenceHelp/files/GUID-706643C9-6164-4F6C-95FB-70B699E99769.htm). Contact-point boundary stops edge roll-over. [Autodesk](https://help.autodesk.com/cloudhelp/2018/ENU/PWRM-ReferenceHelp/files/GUID-433D1678-3298-44C8-869D-CEE9E18F7222.htm) |
| hyperMILL | Boundary, stop surface and milling surface are separate ideas; automatic bore detection can add an unwanted inner path. [third party](https://industrialmonitordirect.com/blogs/knowledgebase/hypermill-z-level-finishing-creating-unwanted-inside-toolpath-fix) |
| SolidCAM HSS | Pick surfaces directly; says no constraint boundary is needed; adjoining check surfaces are avoided. [SolidCAM](https://solidcam.com/cam-modules/hss-high-speed-surfacing/) |
| FreeCAD | Boundary is a separate "dressup" around a box or cylinder. [wiki](https://wiki.freecad.org/CAM_DressupPathBoundary) *(excerpt)* |
| Carbide Create | Limiting to stock means redrawing and trimming vectors. [forum tutorial](https://community.carbide3d.com/t/how-to-limit-cutting-to-the-edge-of-the-stock/61429) |

- **Works:** one tool-to-boundary choice with a picture; a contact option for edge roll-over.
- **Clunky:** the offset sign flips by mode in Fusion. Users expect picked touch surfaces to act as a boundary and they do not. [forum](https://community.carbide3d.com/t/help-with-fusion-360-3d-toolpath-selection/23002) *(excerpt)*
- **Chipwise:** one sign rule, the words "cutter" and "centre" in each choice, and say that entries can start outside. Note the naming trap: Fusion Outside lets the cutter overhang; the Chipwise engine's `Outside` is a keep-out.

## Avoid, fixtures and check surfaces

- Fusion's surface manager groups faces as Machine, Avoid, Ignore or Fixture, with radial and axial clearance, and setup fixtures appear automatically. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MACHINE-AVOID-SURFACES.htm). Where groups overlap, the lower row wins. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDFCF0C83A-507A-48E3-9F08-15F104B20CBF.htm) *(excerpt)*
- Users reported groups that could not be removed. [forum](https://forums.autodesk.com/t5/fusion-manufacture-forum/new-avoid-machine-unable-to-remove-surface-groups/m-p/13050733) *(excerpt)*
- NX planar mill ignores check geometry while generating, and only a gouge check finds it. [Siemens KB](https://support.sw.siemens.com/en-US/okba/PL8016187/) *(excerpt)*
- **Chipwise:** no precedence rules, every zone is "keep clear", show inherited job fixtures read-only in the same place.

## Tool axis and indexed orientation

- Fusion: pick a face for Z and an edge for X, flips, drag handles, and an accessibility preview. The page lists no machine angles or limits. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TOOL-ORIENTATION-EXT.htm). Complaints: flips that appear to do nothing, the wrong way round, one flip changing two axes. [1](https://forums.autodesk.com/t5/fusion-manufacture-forum/tool-orientation-flip-axis-frustration-3-2/td-p/10074103), [2](https://forums.autodesk.com/t5/fusion-manufacture/tool-orientation-goes-wrong-way/m-p/10296970), [3](https://forums.autodesk.com/t5/fusion-manufacture/setup-flip-y-axis-also-flips-x-axis/m-p/7676852) *(excerpts)*
- Fusion orientation faults can first appear when posting: "work plane not supported" and "tool orientation not supported". [1](https://autodesk.com/support/technical/article/Error-Work-Plane-is-not-supported-when-posting-CAM-operations-from-Fusion-360-HSM-CAM), [2](https://autodesk.com/support/technical/article/Post-processor-error-Error-Tool-orientation-is-not-supported) *(excerpts)*. Forum example: an A −90 request rejected by a Pocket NC post. [group](https://groups.google.com/g/pocket-nc/c/VA6a2_jC7Ro) *(excerpt)*
- Mastercam separates work, construction and tool planes. [BU course](https://bu.edu/epic/files/2023/01/19_5-Axis.pdf) *(excerpt)*
- FreeCAD's rotational scan covers the whole model rather than picked faces. [wiki](https://wiki.freecad.org/CAM_Surface) *(excerpt)*
- **Chipwise:** one face pick, then show the rotary angle and angular error immediately, before Apply.

## Operation dialogs and selection

- Fusion chain picking previews the chain on hover. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-GEOMETRY-SELECTION-USING-CHAIN-DIALOG.htm). After a model edit the operation is marked out of date and must be regenerated. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-GEOMETRY-SELECTION-CHAIN-UPDATE.htm)
- NX uses a tangent-face rule for picks; SolidWorks has Select Tangency. [eng-tips](https://www.eng-tips.com/threads/select-faces-on-a-solid-by-tangent-chaining.379054), [SolidWorks](https://help.solidworks.com/2017/English/SolidWorks/sldworks/c_tangent_selection.htm) *(excerpts)*
- NX does not warn when geometry comes from the wrong part. [Siemens KB](https://support.sw.siemens.com/en-US/okba/PL8655984/) *(excerpt)*
- **Chipwise:** preview the chain before the click; always show what will really be cut.

## Wear compensation

- Fusion offers computer, control, wear, inverse wear and off; wear affects finishing passes only, and its sign differs from inverse wear. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID89C78618-20FD-4A82-BFB4-BC66AFE417DD.htm). Sign confusion is a recurring question. [forum](https://forums.autodesk.com/t5/fusion-360-computer-aided/wear-offset-g41/m-p/5570793) *(excerpt)*. Autodesk's blog says the lead line must exceed the offset radius. [blog](https://www.autodesk.com/products/fusion-360/blog/cutter-compensation/) *(excerpt, 403 on open)*
- **Chipwise:** offer two modes only; show a worked sign example and the register range where the mode is chosen.

## Warnings and errors

- Fusion's browser uses separate error, warning, out-of-date and valid icons, and parents show the worst child. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TOOLPATH-STATUS-ICONS.htm). Reading the cause takes a double-click or a log command; warnings can be hidden until regenerated. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/Fusion_CAM_reference_cam_browser_operation_warnings_html.htm). Users asked for more descriptive messages. [idea](https://forums.autodesk.com:443/t5/fusion-360-ideastation-archived/cam-errors-and-warnings-are-not-very-descriptive/idc-p/6346689/highlight/true) *(excerpt)*
- An empty Fusion toolpath has broken downstream rest stock. [forum](https://forums.autodesk.com/t5/fusion-manufacture/empty-toolpath-causes-unusable-stock-model/td-p/12797311) *(excerpt)*
- FreeCAD's FAQ names an oversized tool as a common cause of empty output. [wiki](https://wiki.freecad.org/CAM_FAQ) *(excerpt)*
- **Chipwise:** put the reason on the row and the action next to the reason.

## Simulation and verify

- Fusion marks errors red and warnings orange on the timeline; a list entry jumps the machine to that moment. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-SIMULATE-DISPLAY-ISSUES.htm)
- PowerMill's automatic check keeps only safe sections by default, so the result can have gaps; keeping and listing the colliding moves is a choice. [Autodesk](https://help.autodesk.com/cloudhelp/2019/ENU/PWRM-ReferenceHelp/files/GUID-10D4F2FF-1D84-4F7C-8BD7-DF14C9FD5D1E.htm)
- **Chipwise:** Simulate already has finding jumps. Never trim silently; report what was dropped.

## Simulation together with toolpath editing

| Product | Where simulation lives |
|---|---|
| Fusion | A separate mode: starting it replaces every tab in the Manufacture workspace. Timeline click, drag on the canvas, previous/next move and operation. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-SIMULATION-CONTEXTUAL-ENVIRONMENT.htm). Links, leads, cuts and points can be shown or hidden. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-SIMULATE-DISPLAY-TOOLPATHS.htm) |
| Fusion, out of date | Warns, then allows simulating an invalid toolpath. An unfinished one can be previewed, without its links. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID2E6FC7F2-CE9B-47BA-ACE0-71EDB7ABEBD5.htm) |
| Inventor CAM (HSMWorks family) | The model view becomes a dedicated simulation view. Tool, toolpath and stock toggle separately; path can be whole, before, after, current operation or a tail. [Autodesk](https://help.autodesk.com/cloudhelp/2020/ENU/INVCAM/files/GUID-746B5222-5E9D-4EF4-8566-2F6B1F2312BB.htm). No HSMWorks-specific page was opened. |
| Mastercam | Two places: classic Backplot runs in the graphics window, Verify runs in the simulator, and Backplot can also be a simulator mode. [camInstructor](https://blog.caminstructor.com/mastercam-tips-backplot-interfaces) |
| SolidCAM | Simulate from the tree or from inside the open operation. Simulating one operation starts from raw stock. [Penn wiki](https://medesign.seas.upenn.edu/index.php/Software.SolidCAMMillingSimulationVerifyPlus). Another mode shows the path but no removal. [Penn wiki](https://medesign.seas.upenn.edu/index.php/Software.SolidCAMMillingSimulation3DSimulation) |
| Onshape | Three levels: backplot, stock removal, machine. [Onshape](https://www.onshape.com/en/resource-center/tech-tips/when-to-simulate-verify-or-backplot-in-onshape-cam-studio) |
| Kiri:Moto | A sequence: arrange, slice, preview, animate, export. After a change you slice again. [docs](https://docs.grid.space/kiri-moto/CAM/) |
| Carbide Create | A 3D view of the toolpaths, taught as a lesson of its own. The page does not say where it sits on screen. [course](https://carbide3d.com/hub/courses/create/simulation/) |

**What Fusion shows when an operation is selected**

- Automatic in-process stock: selecting any toolpath in the browser shows the current state of the machined model. It reads as stock **after** that toolpath; the page does not say before or after. Editing removes the stock of that toolpath and the following ones. With it off, simulating one toolpath warns that the in-process stock is missing. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-IPS-OVERVIEW.htm)
- The stock is the simulated result of each toolpath, can be switched on and off, and can be made transparent. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-IN_PROCESS_STOCK.htm). "Result of" is the second sign of after. Simulation also has a transparent option. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDB27B568A-3BBF-48A6-B430-BBA619B906D0.htm)
- Selecting an operation shows its toolpath. [forum](https://forums.autodesk.com/t5/fusion-manufacture-forum/hide-show-toolpath-quickly-amp-efficeintly/m-p/9861202) *(excerpt)*. A setup can show or hide all. [Autodesk](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/Fusion_CAM_how_to_toolpath_display_simulation_toolpath_visibility_html.htm) *(excerpt)*
- Stock hid the toolpath for a turning user; the advice was to turn stock off or make it transparent. [forum](https://forums.autodesk.com/t5/fusion-support/stock-hiding-tool-path-in-manuf-turning/td-p/9872953) *(excerpt)*. Where preview and simulation differ, staff advised trusting simulation. [forum](https://forums.autodesk.com/t5/fusion-support-forum/stock-in-preview-not-being-displayed-properly/m-p/9974228/highlight/true) *(excerpt)*
- Using the previous setup's stock in a new setup was an early request. [idea](https://forums.autodesk.com/t5/fusion-360-ideastation-archived/use-stock-from-previous-operation-in-new-setup/idi-p/5770625) *(excerpt)*
- **Not found:** an official page saying that selecting a setup shows all its toolpaths, or whether the stock is before or after in plain words. Not tried in Fusion itself.

- **Complaints:** too many clicks between changing an operation and seeing it simulated, with a request for a scrubber. [idea](https://forums.autodesk.com/t5/fusion-360-ideastation-archived/tool-path-simulation-scrubber-mode/idc-p/8187301) *(excerpt, 403 on open)*. An operation-coloured timeline in the CAM screen was requested. [idea](https://forums.autodesk.com/t5/fusion-360-ideastation-archived/cam-timeline/idc-p/7539991) *(excerpt)*. Wanting a regenerate-and-verify button inside the operation dialog. [forum](https://forums.autodesk.com/t5/fusion-manufacture-forum/generating-and-viewing-toolpath-while-in-operations-window/m-p/7892087) *(excerpt)*. An old path can stay visible during an edit and does not follow the change. [forum](https://forums.autodesk.com/t5/fusion-manufacture/tool-path-preview-not-showing-while-editing/td-p/12989943) *(excerpt, 403 on open)*. Wanting Mastercam Verify in its own window, to check roughing while programming finishing. [profile](https://www.emastercam.com/profile/10280-beej/content/page/21/) *(excerpt)*
- **Against merging:** the last request wants two separate places at once. Fusion and Inventor both give simulation a dedicated view; the pages do not say why.
- **Chipwise:** selection decides what is shown and played; stock at rest is what the operation meets, unlike Fusion's apparent after; Play starts in place; a stale simulation cannot be played, unlike Fusion's warn-and-continue.
- **Not found:** whether any of these allow editing while simulating. Fusion's and Inventor's pages do not say.

## Where solid information was not found

- **Kiri:Moto:** the [CAM overview](https://docs.grid.space/kiri-moto/CAM/) was opened; it does not cover selection modes or orientation. Its operations page was not read.
- **ESPRIT:** no containment documentation found, only an [open/closed edge tip](https://espritcam.hexagon.com/tutorial/espritr-tips-tricks-adjust-openclosed-edges-in-features) *(excerpt)*.
- **hyperMILL, NX, SolidCAM, Mastercam:** no public official reference for dialogs, status legend or simulation. hyperMILL rests on a third-party article.
- **When Fusion reports rotary limits:** the sources show post-time failures, but do not prove that nothing is reported earlier.
