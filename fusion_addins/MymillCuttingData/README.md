# Cutting data dashboard

Install on macOS: `python fusion_addins/MymillCuttingData/install.py`. The installer retains the repository Nix shell Python runtime. Start MymillCuttingData in Fusion Scripts and Add-Ins, or reopen through Manufacture > Manage > Cutting data. Startup loading is requested by the manifest; restart behavior has not been verified.

Open a CAM document. The dashboard groups toolpaths by setup and shows each tool number, current or calculated RPM/feed/pass values, per-operation aggressiveness, and an Apply button. Each setup divider has a material dropdown. Later setups default to “Use previous material” and inherit the resolved material of the preceding setup. There is no machine-profile selector. Machine settings opens an editor for the configured calculator profile; Save persists validated settings to the external configuration root, with a stale-save check. Populated Fusion machine limits still cap calculations. Each card expands to show its operation-specific bounds, source cutting data, tool reach, calculation diagnostics and warnings.

Toolpath options use one accordion across setups: opening a card closes the others and preserves the clicked card's screen position, within the available page scroll range. Closing options preserves their values and drafts. Background refresh does not reopen a card the user closed.

Finishing Z positioning assumes an already cleared entry: Auto sets plunge feed to the final machine-bounded cutting feed for 2D Contour without roughing passes (From toolpath or Finishing mode), and for other Fusion-classified milling finishing paths such as chamfer and surface finishing. This includes source-data tuning. Roughing mode/passes, adaptive, bore, face, drilling, thread milling, synchronized cycles and CSS are excluded. An enabled ramp keeps the existing axial estimate/source feed. Disabled ramping ignores its readable type; when enabled state is unknown, a ramp/plunge type keeps the old feed while absent or noRamp permits positioning. Missing entry metadata uses the clear-entry assumption. This is an assumption, not stock or clearance analysis; cutting-load and ramp calculations stay unchanged.

Operations with an ordinary milling profile offer **Entry → Plunge feed** in mm/min or in/min as an explicit exception. Leave it empty for Auto, or enter the plunge feed for that operation. It is saved with the operation, reset returns to Auto, and explicit feeds must be positive and within the effective machine feed limit. Whether Auto is the cutting feed follows the selected profile's declared clear-entry assumption, which Adjust names. Existing cutting data edits its plunge feed as a starting value instead. The override wins over finishing Auto, without changing cutting feed, ramp feed or its axial ceiling. Drilling/tapping, thread milling and other source-data operations keep their existing policies. The independent recipe generator retains its existing automatic plunge recommendations.

Result metrics remain blank until a recipe is calculated or applied; queued and calculating phases appear on the affected card. Opening a supported native operation editor queues calculation only when it has no valid recipe for its current operation fingerprint and settings revision. Refreshing and reopening reuse valid results; Apply records its post-write fingerprint so its own outputs do not trigger recalculation. Edits in the native editor invalidate the recipe through the existing conservative operation fingerprint. Failed automatic attempts wait for an input change; “Retry calculation” appears in Details for an explicit retry. The cache lasts for the active document session and is cleared on document change or add-in reload. The dashboard follows Fusion’s resolved theme and refreshes automatically through events and a 2.5-second poll. Numeric edits commit on blur or Enter, then wait 300 ms before local recalculation; slider drags wait until release. Calculations run in one calculator process that stays running (`calculator_client.py`, `mymill_feeds/calculator_server.py`), so they skip Python start-up; the process is replaced when calculator code, `runtime.json` or the environment changes, and a calculation runs in a fresh process while it is busy or when it cannot start or stops. Active controls retain their DOM nodes, focus, and text during input, polling, and result updates. Results update in place; outdated calculation revisions cannot be applied. Recalculation is shown with a spinner on each queued or recalculating operation. Missing required values receive red field borders and block calculation/Apply. Individual cards or the selected operation set can be calculated/applied. Selecting a global default does not overwrite per-operation settings until “Use for selected” is clicked. Selections, per-operation bounds/aggressiveness, setup materials and units persist in local browser storage, keyed by document and stable operation/setup IDs. A tool or capability-mode change resets incompatible bounds. No tools or presets are created.

Apply requires the exact calculated settings revision and an unchanged operation fingerprint. It reports per-operation failures; successful operations are retained while failing operations use the same rollback contract as single-operation Apply. With a native operation editor open, only that operation may be applied; the dashboard shows only that operation. Closing the editor restores the full list. Review the native editor and use OK/Cancel as usual. Closed-editor writes are immediate document edits. Optional regeneration is off by default, starts only for successfully applied operations, and is deferred while a native editor is open. It never posts NC or runs a machine.

The typed cutting-data interface covers machining operations exposing active editable controls across 2D/3D milling, rotary/multiaxis, turning, drilling and cutting. Non-cutting operations have disabled cards. Missing tools and per-operation read errors are shown on their cards without hiding the rest of the document.

| Load-model operation | Inputs and applied pass controls |
| --- | --- |
| 2D Adaptive | Deeper/lighter engagement plan or preserved radial controls; nominal, deviation and derived peak checked |
| Face | Automatic tool/material RPM, explicit chipload and axial limits for indexable tools, maximum stepdown and stepover |
| 2D Contour | Maximum stepdown; maximum stepover if roughing passes are enabled |
| Bore | Helix pitch; selected internal cylindrical faces with a single radial pass and computer compensation |
| Drill / spot drill | Automatic tool/material RPM, feed-per-revolution bound; drilling, chip-breaking or deep-drilling cycle |

Other compatible roughing strategies exposing maximumStepdown and optimalLoad/maximumStepover with a flat or bullnose cutter reuse the existing load model automatically.

The tool's Fusion type decides its family, through the engine's table of Fusion tool types (`mymill_feeds/fusion_tool_types.py`, see `docs/feeds/tool-types.md`), refined by flute count and corner radius. Each cutting profile in the catalogue lists the families it fits: end mills, face mills, ball and chamfer mills, drills and spot drills get milling or drilling profiles; taps, thread mills and reamers their own process profiles. A type no profile lists, such as a center drill or lollipop mill, uses existing-data tuning.

All other machining strategies and cutter geometries use existing-data tuning, explicitly identified in Details. It reads editable spindle/feed controls and active linear pass increments through parameter metadata. The starting RPM and feeds come from the open operation, remain stable through repeated Apply, and are bounded by the selected machine profile and populated Fusion limits. The slider permits 50% to 100% of the source feed; existing pass increments may be reduced without a load model. It does not infer material-specific chipload, force, power, deflection or remaining stock. Inactive modes, angular spacing, counts, cusp heights and pitch are preserved. Unknown future strategy names using the same typed interface require no registration. New parameter semantics may still require investigation.

Turning constant-surface-speed mode preserves surface speed and bounds the active RPM cap; active feed/rev values use length units. Synchronized tapping/threading retains pitch: editable linear feeds follow RPM times pitch, and derived controls remain under CAM ownership. Geometry, cycles, per-revolution/per-minute modes and coolant are preserved. Nonstandard/complex Bore, Drill, and ball/chamfer/thread-mill geometries use this explicit-source tuning path rather than an inappropriate milling load model.

For a contour explicitly reporting no roughing passes, **Finish allowance** defaults to min(0.25 mm, cutter diameter), and Max stepdown defaults to usable flute length capped by reach. The allowance is an incoming radial-stock assumption based on the reported 0.1–0.25 mm finishing workload; it is not the outgoing Stock to Leave control or a stock measurement. Explicit bounds, including an explicit full-diameter allowance, remain unchanged. Unknown or mixed/roughing contours retain conservative defaults. The palette does not enable radial roughing passes or reduce the modeled allowance to manufacture a deeper answer. For a bore, it uses a conservative full-width load assumption and converts the modeled contact feed around the circle, once, to the full 3D tool-center helix speed Fusion receives (pitch included), using the smallest selected cylinder minus radial stock. Planar circles keep the XY tool-center feed. Helix engagement and remaining stock are not measured; multiple radial/finishing passes and non-computer compensation use source-data tuning. The pitch is Z advance per circle, not total hole depth. Drilling changes only spindle RPM and plunge feed; cycle, peck depth, hole depth and tip compensation are preserved. Tapping, reaming and other cycle models use the universal source-data path, with pitch preserved for synchronized cutting.

Facing and drilling calculate RPM from tool/material cutting-speed data and machine limits, with optional paired cutting-speed overrides and an RPM cap. Indexable face mills require chipload min/max and maximum axial depth; accepted limits are saved to the document tool by material. Drill feed per revolution from the operation is the upper bound. An operation without one takes the engine's drill feed table (RedLine's HSS and carbide drill feeds by diameter and material), and one more than 10% above that table gets a warning. The calculation may lower the feed, down to a 0.02 mm chip per lip, to fit the spindle's torque, and warns when it goes below half. A twist drill's optional Pilot hole makes it cut only the ring outside the pilot, and a drill that still needs more torque than the spindle has is told which pilot sizes, or which steps through smaller drills, would fit. An optional hole depth applies deep-hole derating (3xD and deeper) to automatic speed and the feed bound; Fusion's hole depth is not read automatically. Stored operation data is not manufacturer guidance or evidence of a tested cut. Insert geometry, drill buckling and chip evacuation are not modeled; drill thrust is estimated and shown.

Contours and adaptive/report operations with known preserved radial engagement first try the requested maximum depth with the existing load checks and chip/speed bounds. If that search finds no cut, the adapter retains the prior variable-depth MRR result as a baseline, then tries up to eight descending fixed depths above it (or down to the hard floor if there is no baseline). It selects the deepest found tested candidate; feasibility is not assumed monotonic and a globally deepest cut or shortest cycle is not claimed. At a fixed depth the existing solver maximizes MRR/feed. Diagnostics distinguish this adapter preference from the unchanged core objective. Modeled depth is a conservative maximumStepdown upper bound; Fusion's final/even passes can be smaller.

Adaptive operations default to **Prefer deeper cuts**. With known nominal and derived peak engagement, the calculation may reduce radial width to reach the depth target, bounded by the current peak, user maximum, and a preferred 5–25% nominal-diameter band. It preserves the source deviation ratio, writes nominal optimalLoad and absolute loadDeviation together, and verifies the derived maximumLoad; it never writes the modeled peak as nominal. Recalculating an already-installed deep/light target retains its radial point. **Keep current engagement** preserves the original controls and verifies nominal/peak readback. Missing API policy retains the prior preserve behavior. Unavailable, nonfinite or inconsistent peak data is refused; strict deflection/load/chip and explicit depth bounds still apply. These are declared control envelopes, not measured transient engagement.

For rectangular facing with resolved removal depth, the adapter compares the existing MRR result with bounded equal-depth and raster-width alternatives, using an explicit rectangular travel estimate. It can trade wide/shallow cuts for fewer depth levels with narrower engagement. It retains the chipload floor and every declared cutter/machine/depth limit. The estimate uses native stock dimensions, pass extension/direction, and first-partial-stripe span; it does not simulate acceleration, actual stock removal, collisions or insert dynamics. Unsupported stock/boundaries keep the steady-cut MRR policy. A native disposable 170×105 mm fixture validated a 2 mm / 6.5625 mm facing candidate: one depth level and 127.36 s versus eleven levels and 172.57 s, with first/straight-stripe engagement within its selected width. This is generated-path validation, not physical cutting acceptance.

Known internal finishing circles now use geometric feed conversion. The adapter proves a constant-diameter flat cutter, complete closed circles normal to the tool axis, computer compensation, and the documented unreverted outside-higher-cylinder placement using first-input adjacency and trimmed cylinder/plane boundaries. Raw BRep edge direction alone is insufficient. Mixed/ambiguous geometry is refused rather than mislabeled as a straight contour. Native CAM-owned arc conversion is refused to prevent double correction. The load model uses the annular equivalent radial width at peripheral feed as a conservative linear-equivalent estimate, then converts the applied cutting/lead/plunge feeds once to tool-center feed. Incoming stock remains the entered Finish allowance; outgoing Stock to Leave changes the contact diameter but is not inferred incoming stock. Result load/MRR references and applied feed reference are reported separately.

Machining-time cache keys include all operation parameters and the generation cohort. The card shows no projected cycle time; the facing raster estimate is labeled separately. Ramp details show the configured angle and modeled axial ceiling. The current 2° ramp angle is preserved; no higher angle is inferred from the prior healthy 150% feed report.

**Min stepdown** is optional and limits the calculated maximum stepdown, alongside **Max stepdown**. Leave it empty for automatic selection. An entered minimum is saved with the operation and is never relaxed by fallback; an impossible range reports an error. For a single-depth finishing contour, set the minimum and maximum to the wall depth and enter the radial stock actually being removed as WOC. Fusion can still split depths according to its own final-pass and even-stepdown settings. Bore operations offer the same bounds as Min/Max helix pitch. Adaptive engagement follows the chosen engagement policy; its depth stays within the requested minimum/maximum range.

Details show estimated peak cutting force and deflection for milling (see `docs/feeds/load-model.md`). Tapping cycles with a tap tool calculate RPM from the tap speed table and write spindle speed only (Fusion keeps feed at pitch x RPM). Thread operations with a thread mill calculate RPM, the full 3D tool-centre helix feed (pitch included) and radial passes. Reaming cycles with a reamer calculate RPM within the reaming speed data at a fixed feed per revolution, from the entered pilot hole.

Apply writes overrides directly to each selected operation, preserving its tool and base preset. It creates no tools or persistent presets and does not edit shared presets. Repeated Apply replaces the operation's values. The editor target stays fixed while open. Fusion's preset dropdown may continue displaying the base preset name instead of adding “(custom)”. Coolant, geometry and heights are preserved. Spindle and cutting/entry/exit/transition/ramp/plunge feeds are written for milling; multiple depths are enabled for Adaptive, Face and Contour. Apply checks that every required control exists before writing, and verifies all written feed, speed, pass and mode values afterward. Nonfinite readback is rejected. Failed writes restore every attempted expression; any rejected restoration is reported as incomplete rollback. Active control metadata is included in the calculation fingerprint, so changed parameter modes require recalculation. Review the native Tool and Passes tabs before accepting an open-editor edit. Regeneration is optional; posting is outside this add-in. Private contract module names prevent another add-in or a reload from reusing stale functions.

Populated Fusion machine limits cap the selected local profile. Missing/zero limits fall back to that profile. The local power and deflection model remains an approximation, not physical machining acceptance.

Earlier validation: 243 source tests passed, including all 70 live-discovered strategy schemas (59 with editable machining data; 11 non-cutting/control-only schemas excluded). DOM contract checks exercised all 59 generic palette cases and the original eight adapter operations. Actual Fusion parameter writes/readback passed for 3D Adaptive, Pocket, Parallel, 3D Contour and Thread in a disposable document, with tool-library records and neighboring operations unchanged. These are API/integration checks; the test harness supplies the editor-state guard and does not establish visible native-editor refresh for these new strategies. Prior live Calculate/Apply button checks verified repeated Adaptive editing. Visible native refresh for those five generic strategies still needs verification. Restart loading and physical machining suitability are not verified.

API references: [CAMParameter metadata](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/cam_CAMParameter.htm), [parameter unit types](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/cam_FloatParameterValueTypes.htm), and [compatible strategies](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/CAMIntroduction_UM.htm).


Dashboard validation: source/worker tests cover failed-job isolation, machine-limit intersection, settings revision rejection, document changes, open-editor operation isolation, and the shared write/rollback path. Node state tests verify independent operation bounds and setup defaults. The interactive preview uses sample adapter operations and simulated writes; it is not a live Fusion or cutting validation. Live dashboard loading, native-editor stepdown refresh/Cancel, focused-editor scoping, and closed-editor two-operation batch Apply passed in a disposable document. The panel theme and refreshed controls loaded live; opening T15 automatically calculated and displayed a 75 mm/min plunge recipe before Apply. The new machine-menu interaction and red-field behavior passed in the simulated browser preview; machine saves and stale/invalid-save rejection passed against a temporary configuration directory. Native OK later regenerated the disposable contour successfully; physical cutting remains unverified.

Modeled drilling and facing calculate RPM automatically from tool/material defaults, intersected with machine limits and an optional maximum RPM. Existing operation RPM is not a recommendation input. Manual cutting-speed min/max in m/min are optional paired overrides; blank fields use defaults. Recommendations identify their speed-data source. Drill Max feed/rev is a hard ceiling only when entered; empty uses the profile's drill data, never the operation's current feed, so Apply and reload can't ratchet it down. Face feed/tooth remains an explicit bound. Source-data tuning for other operations retains its clearly labeled source RPM.

Modeled milling bounds generally default to 80% of flute length (capped by reach) for DOC and 100% of diameter for WOC. Finish-only contours instead default to full usable flute length and a declared 0.25 mm incoming radial allowance. Max stepdown is automatically capped at the shorter of flute length and stickout; a larger entered ceiling does not block calculation. An explicit Min stepdown above that effective cap still reports an impossible range. Requested and effective ceilings are recorded in calculation diagnostics. Bounds are search ceilings; the selected maximumStepdown becomes the command on Apply, not a promise that each actual pass has that depth. Bore retains its helix-pitch semantics. Inherited numeric values appear gray; entering a value makes an override and clearing restores the default. Saved bounds are retained as overrides when their provenance is unknown; clear a field or reset to use the new defaults.

Bounds use one text input: `80%` accepts a percentage, and `5` accepts a length in the selected mm/in units. Modeled DOC percentages use flute length; WOC percentages use diameter. Source-data pass percentages use their preserved original ceiling, and bore pitch uses its original pitch. Changing the display mode alone does not invalidate a calculation. Reset selected restores the selected operations’ saved defaults, clears overrides and queues recalculation without writing CAM; in an open editor it affects only that operation. Setup materials and machine configuration are retained. Brief warnings remain visible; full calculation assumptions are collapsed.


The **Insert information** button on indexable Face operations opens an optional specification form (manufacturer, part number, grade, entering angle, nose radius and cutting-edge length). **Save to tool** stores a versioned JSON attribute in `MymillCuttingData/insert-v1` on the document tool, with conflict detection and write readback. Operations using that document tool share its insert information. Unknown values stay blank; these specifications do not yet change calculator results. Saving shared metadata requires the native operation editor closed. This does not automatically update the source/local/cloud tool library. Document save/reopen and library copying still require live persistence verification.

Indexable facing limits are required fields in each operation's details. Missing
or invalid chipload bounds and axial depth are highlighted red. After input is
idle, a complete valid set is saved automatically in the document tool's
`MymillCuttingData/facing-limits-v1` attribute, keyed by resolved material.
Operations using that exact tool reuse the saved defaults; smaller operation DOC
caps remain independent. Saving waits while the native toolpath editor is open.
Failures remain visible and do not change accepted CAM values. User entries are
recorded as `user_assumption`; persistence does not validate insert loading.
Unlinked document copies are not matched to hub tools by name or tool number.


Each operation card has a **Profile** and a **Cut load** control on its face.
The profile is the kind of cut (Roughing, Slotting, Wall finishing, Facing,
Drilling, ...), from the worker's cutting-profile catalogue, which is the only
source of profile names, ranges, entry policies and assumptions. The list holds
the profiles that fit the operation and tool, plus **Existing cutting data** on
every supported operation as the way to keep the operation's own values:

- The adapter's `capabilities.profile_scope` decides whether a modeled profile
  may be offered at all; its reason (for example circular milling without
  validated contact-circle controls) is shown on the card and in Details. The
  legacy `capabilities.mode` no longer decides anything here.
- The tool family is the worker's: the exact Fusion type, refined by an entered
  flute count or corner radius before the tool's NOF and RE. A type without a
  load model is never treated as an end mill; it gets only existing data.
- Hole profiles follow the actual cycle: Drilling for drilling, chip-breaking
  and deep-drilling cycles; Tapping only for a tap on a tapping cycle; Reaming
  only for a reamer on a reaming cycle. Milling profiles need a milling
  category and a writable RPM and mm/min feed.
- **Auto** mirrors the native resolver: the first suggestion rule naming the
  operation whose profile fits the tool, a family default only for an unnamed
  operation, and otherwise existing data. After a calculation it shows the
  profile the worker resolved. An unrecognized operation can still be given a
  compatible milling profile by hand.

An unknown or incompatible saved profile stays visible and blocks calculation.
The profile supplies the stepdown/WOC search ranges, so empty bound fields mean
the profile's range; after a calculation their placeholders show the range
searched. A saved Max WOC below the width a profile fixes (full-width slotting)
is a conflict the worker refuses, so the field is flagged until cleared. Adjust
shows only the selected profile's fields; existing data shows its starting
values, plunge feed included.

Some profiles need inputs Fusion doesn't provide: Drilling needs a **Hole
depth** (Fusion's per-hole heights aren't read) and Reaming its **Pilot hole**.
The card asks for them by name with a field of its own and calculates once they
are entered; Tapping takes an optional tap drill (otherwise the standard
diameter minus pitch is assumed and said so). Inputs the worker reports missing
that Fusion owns, such as thread geometry, are named with existing data as the
way out. Chamfer mills need their full **Included angle** (and show the tip
diameter, which may be 0 for a pointed tip) in the tool-data rows.

Cut load is a position on the selected profile's load scale: Chill (0), Normal
(50, the default) and Heavy (100, the profile's full-load reference). It is not
a percentage of force. For milling profiles lower positions re-solve under a
smaller modeled average cutting-force budget; chipload and speed floors and
tool and machine limits stay, and the peak force is reported but never
budgeted. Details reports the budget in newtons and as a share of the
reference, separately from the position, and says workholding capacity isn't
checked. If no cut fits a lighter position without going below the floors, the
card says so rather than relaxing them. For tapping and reaming Cut load
selects spindle speed only: a tap's pitch and a reamer's feed per revolution
stay fixed, so the feed in mm/min follows RPM, and torque does not drop with
speed. Existing cutting data has no load model, so the slider is disabled
there and its result ignores the position.

Profile and Cut load are saved with the other job settings in the document.
Calculations wait for the catalogue; a backend without one is reported rather
than falling back to the old behavior. Older palettes' choices migrate once:
an explicit Cutting mode becomes Roughing (Roughing, HSM) or Wall finishing
(Finishing), an inherited one becomes Auto, and an explicit Intensity keeps its
numeric position as Cut load. The old `MymillCuttingData/intensity-v1`
attribute is only read, once and only while the document has no Cut load of its
own; it is never written or cleared. Old recipes are invalidated once, and a
card notice says what carried over and that the new scale gives different
results; any CAM change still needs an ordinary Apply. Reset restores Auto,
Normal and the profile ranges.

The panel calculates valid included operations automatically. Numeric inputs stay
as drafts while typing and commit on blur or Enter; Cut load changes wait for
idle or slider release. Cards and editable inputs keep their DOM nodes as results
and source data arrive. Apply stays disabled for drafts, invalid inputs or stale
result revisions. Setup material inheritance stops at an explicit downstream
material. Opening a native editor scopes the panel to that operation; Apply
changes that edit, and Fusion OK/Cancel decides whether it is retained.

Apply captures the submitted document and settings revision. Inputs may still be edited while it returns; a newer edit or draft is never labeled Applied by the old receipt. A receipt for a previous document refreshes the active document instead of restoring the old workspace.


The profile is independent of the native CAM strategy and never switches
Fusion's actual toolpath strategy. Changing it retains user bounds and queues a
new calculation. Stepdown and WOC chips show what Fusion receives: a 2D
Adaptive's WOC is the written nominal optimal load, with the modeled peak in
Details. A width without a writable radial control (a finishing-only contour)
is marked *assumed*: a load assumption that Apply does not change and that never
counts as a path change. A width the profile fixes (full-width slotting) is
marked *fixed*; a tap's pitch and a reamer's feed per revolution show the same
way. Details names each value against Fusion's own parameter (written on Apply)
or as a load assumption, and shows depth passes only when the worker counted
them from the programmed depth. Apply needs the worker's full result: the
profile resolution with its catalogue entry and version, a Cut load report for
the current position (applied, or not modeled for existing data) and a pass
plan with recognized roles. Anything else, or an error note, blocks Apply.
Chipwise doesn't predict cycle time, so the card shows Fusion's own machining
time, and after Apply the regenerated time next to the time before it.

For 2D Adaptive and 2D Contour end mills, Adjust also offers a separate radial chip-thinning
policy: inherit from the profile, use engine correction, or turn correction off
when CAM/user settings own it. Engine correction uses declared WOC; the panel does
not measure stock engagement or alter Fusion’s feed optimization. Calculation
details show the effective policy. Finishing uses the existing finishing chipload
profile; surface finish and transient engagement are not predicted. A 2D Contour
inherits correction from its finishing profile, so a light finishing wall gets a
raised feed and a note to turn on feed optimization for inner corners; choose
**Handled in CAM** when Fusion or the toolmaker data already corrects it.


Live acceptance on 2026-10-04 used a disposable copy with Face, Contour and Bore
operations. A real panel-button Bore Apply refreshed the native cutting, ramp and
plunge feed fields without creating a tool or preset. A Finishing-mode contour
recipe, applied through the production handler while its native editor was open,
showed 390.745 mm/min cutting feed and 3 mm stepdown; Cancel restored every scalar
CAM value. A real Roughing calculation from the open contour editor produced
670.3695 mm/min cutting feed and 2.5 mm stepdown; native OK retained every written
value and regenerated a valid path. Both neighboring operations remained
unchanged. The contour trials invoked the production handler through a temporary
SDK event, not the panel button. An in-flight result from the disposable document
was discarded after switching to the original document, with no cached recipe
left there. No machining values were written to the original job.

Fusion can normalize a flat end mill's zero tip diameter to the cutter diameter
during native Apply. The panel treats those two representations as the same tool,
preserving bounds, mode and the Apply receipt; raw exported geometry stays intact.
Other tool types and actual diameter, flute, reach, radius and angle changes remain
distinct. Focused validation passed 44 Node dashboard tests and 73 Python
dashboard, Apply transaction and engine-mode tests. Browser preview interaction
verified mode and chip-thinning choices retaining absolute DOC and percentage WOC
caps; its writes are simulated. HSM has engine/source coverage and preview
interaction coverage, but no new native Adaptive HSM acceptance trial.


Adaptive helix entries now receive an independent ramp estimate using the actual
operation’s angle, taper and diameter bounds, a load-checked full-width slotting
reference at the cutting RPM, and separate axial/machine caps. Unknown or
unsupported entries preserve their source ramp feed and independent spindle
setting. The panel displays Ramp and Plunge separately in Details.

For plain aluminum, eligible shallow adaptive helices request a reference chipload ceiling 1.5 times the reduced slotting profile at the chosen intensity. This policy is informed by the operator reporting healthy cutting at 150% override on both current aluminum ramps; it is not tool-maker certification. The original chipload floor is retained and an applicable exact tool-data chipload maximum remains a cap. The NEW full-width reference at pitch-per-orbit is solved under the same machine/load limits before circular conversion. Diagnostics report base/requested/capped/applied chipload and selected ratio; the actual ramp can increase by less than 1.5 or remain at source if no valid reference is found. Axial, machine and circular center-path limits remain in force; core and recipe policies are unchanged.

The preference for light radial finishing cuts with long axial engagement is consistent with [Harvey's finishing guidance](https://www.harveyperformance.com/in-the-loupe/common-challenges-deep-cavity-milling/). The internal circular center-feed conversion follows [Sandvik's milling formulas](https://www.sandvik.coromant.com/en-gb/knowledge/machining-formulas-definitions/milling-formulas-definitions). These support the geometry/strategy distinction, not the operator-specific 1.5 policy or physical acceptance of a new cut.

Live validation on 2026-10-05 used a temporary duplicate of a 3D Adaptive
operation with the same T22 tool, machine, material and 75% intensity. Apply
through the production handler while the native editor was open displayed
189.149 mm/min Ramp and 174.726 mm/min Plunge; RPM, cutting feed, DOC and WOC
were unchanged. Native OK retained the values. The generated helix audit
contained 838 ramp records at 189.149 mm/min. The duplicate and temporary NC
node were removed, and all original operation expressions and the document
tool library were verified unchanged. The handler trial was SDK-triggered; it
was not a panel-button click. Generic tool assumptions and physical entry loads
remain unverified.

The card's RPM and feed show the current Fusion value and the new one; a change of
25% or more also shows its tinted percent. Until a calculation has values, the card
shows no metric row and the status pill says why. Short warnings appear on the card;
longer engine notes are listed under Adjust › Calculation details. The Adjust panel
shows the share of every measured limit used, and hovering the card's Cut load
label says what the slider changes for that profile. Units switch with the mm/in
toggle, the header names the active machine profile, and "Regenerate toolpaths after
Apply" and the selection count sit beside the Apply button. Each setup's material is
a single row under its heading.

**Compact** shows one row per operation (status dot, RPM and feed with percent
change); click a row to open its full card. **Needs attention** hides operations
that are fine: it keeps blocked or failed cards, cards whose RPM or feed would
change by 25% or more, and cards with a problem note: deflection over the tool's
limit, a lighter fallback cut, a chip below the minimum (rubbing), reaming stock
outside 0.1-0.2 mm, a spindle too fast for the tap, or an estimated thread
diameter. Warning notes in the result plan, a result that cannot be applied and
a pending migration notice also count. These show as a short line on the card.
Assumptions (helix, stickout, generic face-mill model) and engine explanations do
not count. Compact rows still name the profile and a non-Normal Cut load.
Each setup collapses from its heading. These view choices are saved with the
document's other panel settings.

Indexable face mills still have no built-in cutting data. Under Tool cutting limits
the palette offers "Copy from <material>" when the same tool already has complete
limits saved for another material, and shows the insert's cutting-edge length when
insert information is saved. Copied values are saved for the current material only
after they pass validation, so check them before Apply. The card's load chip reads
"Limited by" only at 95% or more of a limit, and "Highest load" below that.

**Missing and assumed tool values.** When a load-model calculation needs a tool
value the Fusion tool lacks (stickout, flute length, flute count or tool
material), the card says so ("Tool data needed") with an input for each
value, instead of failing with a generic error. Values the engine only assumed
(body length used as stickout, the 30 degree helix default) are listed as
"assumed", with Keep to accept them or an input to replace them. Entered values
are used at once for every operation with that tool and are remembered in the
palette until saved. Only the first visible card using the tool asks for its
values; other cards with that tool point to it. While a value is missing, only the
missing ones are listed; assumed values come back for review once it calculates.

**Save to tool** writes the entered values to the document tool as the
`MymillCuttingData/tool-values-v1` attribute (with readback and rollback, and
operation cutting values preserved), then upserts them into a Fusion tool
library chosen in the dialog. The list holds every library under the hub,
cloud, local and network locations; Fusion's sample libraries are left out. It
preselects the library that holds this tool's Fusion id, otherwise the last
library saved to. The library tool is matched by Fusion id, then vendor and
product id, then tool number with the same type, diameter, flutes and flute
length; when none matches, the document tool is added to the library. The
library is re-read to confirm the values stuck. If the library write fails the
document save stands and the failure is reported. Saved values take precedence
over the tool's own fields in calculations. Not yet verified live in Fusion:
library listing, the library write and readback, and whether added tools keep
their attributes.

Bounds, modes and setup materials chosen in the palette are also saved in the
Fusion document: each setup carries `MymillCuttingData/setup-v1` (its material)
and each operation `MymillCuttingData/operation-v1` (the overridden bounds,
profile, Cut load, chip thinning, speed caps and their mm/% display). A reopened
or shared .f3d, or a cleared palette cache, picks them up. A value changed in
the document since the palette last saw it wins, and saving waits while the
toolpath editor is open.
Whether setup and operation attributes survive save and reopen is still to be
checked live.

"Regenerate toolpaths after Apply" is now on by default (an earlier saved
choice is reset once). After Apply the card's cycle chip shows Fusion's
machining time for the regenerated toolpath next to the time before Apply, or
"regenerate" while the toolpath is out of date. If RPM or feed is changed in
Fusion after Apply (anything other than back to the values before Apply, as
Cancel or undo does), the card says what changed, counts under Needs
attention, and is left out of the next Apply-all until ticked again.

**Check job** (header) runs before posting and lists what to fix and what to
check, then the tools to load (number, description, diameter, stickout, Z
offset from `tool.tbl` when available, and how many operations use each). Tools
can be prepared before they are entered in the machine table. For known table
entries, it blocks on a diameter more than 0.01 mm off or a zero Z offset. It
also blocks on one number used for two tools, probing on anything but T99, Fusion's
manual-tool-change flag (the LinuxCNC post then skips M6), an NC program whose
post property Use rigid tapping is on while the job taps, and missing or
out-of-date toolpaths. It warns when `tool.tbl` cannot be read, a vendor
product appears under two numbers, tapping is present but no NC program states
its rigid-tapping setting, or calculated feeds are not yet applied. `tool.tbl`
is read from the configuration root and never written; its values are taken as
millimeters. The check itself lives in `mymill_feeds/job_check.py`. Reading NC
program post properties and the manual-tool-change field name are still to be
confirmed live.
