# Fusion tool types

One table, `FUSION_TOOL_TYPES` in `mymill_feeds/fusion_tool_types.py`, decides which load model a tool gets. The engine's tool import and the Fusion add-in both read it; the add-in loads the file by path, as it does `operation_modes.py`. The family comes from the tool's `type` alone. Its name and description never change it, so a flat end mill described as a "ball-bearing slot cutter" stays a flat end mill.

| Fusion tool type | Family |
| --- | --- |
| Flat end mill | `flat_endmill`; `bullnose_endmill` with a corner radius, `single_flute_endmill` with one flute |
| Bull nose end mill | `bullnose_endmill` |
| Ball end mill | `ball_endmill` |
| Face mill | `face_mill` |
| Chamfer mill, engrave/chamfer mill | `chamfer_mill` |
| Drill | `drill` |
| Spot drill | `spot_drill` |
| Every other type in Fusion's supported tools reference | none |

Types with no family have no load model: tapered, radius, dovetail, lollipop and slot mills, thread mills, circle segment tools, center drills, boring bars, counterbores, countersinks, reamers, taps, turning tools, waterjet, laser and plasma cutters, probes, holders and depositing tools. A center drill is among them because its speed belongs to its pilot and its load to its 60 degree countersink, and the spot drill model has neither. A record may also carry a chipwise family name as its type, as catalog records do. A type that is not in the table is refused rather than guessed, so a new Fusion type is added to the table deliberately.

What happens to a tool without a family:

- The palette tunes the operation's existing feeds within the machine's limits (baseline mode). The palette's load model also covers fewer families than the engine: ball and chamfer mills use baseline mode there too.
- The recipe generator skips the tool, and its summary lists each skipped tool with the reason, such as "no load model for Fusion tool type 'reamer'".
- Tapping cycles and thread operations calculate taps and thread mills themselves. Only Fusion's tap types count as taps; a tapered mill is not one. Until thread mills have their own model, the thread operation calculates one as an end mill cutting along its engaged flute.

## Default helix angles

Fusion tools have no helix field, so the import assumes one per family and says so on the card ("missing helix angle; using 14 degrees"). The angle can be entered as a tool value.

| Family | Helix |
| --- | --- |
| End mills (flat, single-flute, bull nose, ball) and drills | 30 degrees |
| Chamfer mills and spot drills | 0 degrees (straight flutes) |
| Face mills | 14 degrees |

14 degrees is the load model's neutral angle (see [load model](load-model.md)), so a face mill's inserts get neither the helix credit of a 30 degree end mill nor a straight-flute penalty. Against the old 30 degree default for every tool, a face mill's modeled power and torque rise about 19% and a chamfer mill's about 36%. Drills and spot drills get no helix credit in the load model, so their default only affects the reported geometry.
