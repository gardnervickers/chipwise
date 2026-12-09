# #83 audit: finishing and face commands, values set from a pick

Gardner's rule: any geometric value can be set by picking a face, edge or point, plus an offset, as in Fusion. This audits the length and angle settings of the finishing and face commands (Face stock, Parallel, Waterline, Steep and shallow, Scallop, Flat finish, Finish walls, Swarf, Rest finish and rest roughing, Pencil, Trace, Chamfer), on main as of 2026-12-09, from `cam/web-next/tests/fixtures/operation-kinds.json` and the `field.pick` hooks in `crates/chipwise-cam-server/src/workbench.rs`.

A value is **geometric** when it names a place, size or direction on the part. A **process** value (stepover, stepdown, allowances, lead sizes, feeds) is typed in Fusion too, and stays typed here.

## Already picked

| Setting | Commands | Pick |
|---|---|---|
| Clearance Z, Retract Z, Depth limit Z, Total depth | all | Heights panel: a face, edge or point plus an offset (linked) |
| Pass angle | Face stock, Parallel, Steep and shallow, Flat finish, Rest | An edge on the part (`edgeAngle`) |
| Slope from, Slope to, Steep from, Steep slope threshold | 3D finishes, Rest, Pencil | A face on the part (`faceSlope`) |
| Start point | Finish walls | A place along a picked edge (`startPoint`, linked) |
| Tangential extension (Trace) | Trace | Per-chain start and end extensions in the chain editor |

## Geometric values still typed

| Setting | Commands | Proposed pick | Value |
|---|---|---|---|
| Reference corner radius | Rest finish, Rest roughing, Pencil | A fillet or cylinder face (`faceRadius`) | The face's radius |
| Reference diameter | Rest finish, Rest roughing, Pencil | A fillet or cylinder face (`faceDiameter`) | Twice its radius |
| Cut over holes up to | Flat finish | A hole's wall (`faceDiameter`) | The hole's diameter |
| Chamfer width | Chamfer | A modelled chamfer face (`chamferWidth`) | Its width across the edge |
| Angle | Chamfer | A modelled chamfer face (`faceSlope`, existing) | Its slope |
| Depth | Trace | A point or edge below the traced edge (`depthBelow`, linked) | Height of the traced edge minus the pick's height |
| Stickout | all | The deepest point the tool must reach (`reachPoint`, linked) | Computed by the planner: stock top minus the point's height, plus the holder clearance, so it follows the stock |

`reachPoint` and `depthBelow` stay linked: the stored value is the pick (`{face|edge, at}`), and the planner turns it into a length on every plan, as `startPoint` does. The others read a number once, as `edgeAngle` and `faceSlope` do.

## Process values, typed as in Fusion

Stepover, Stepdown, Leave on walls and floors, Stock to leave, Final skim, Pass extension and Stock offset (Face stock), Stay down within, Ramp angle, lead-in and lead-out sizes, Rest tolerance, Rest overlap, Reference allowance, Slope overlap and Tool tip offset. Fusion types each of these on the toolpath. None of them is a place or size on the part.

## Who builds what

- Workbench pick modes (`cam/workbench/main.js` `pickValue`, `ui/fields.js` `PICKS`): the geometry picking thread. New modes: `faceRadius`, `faceDiameter`, `chamferWidth`, `depthBelow` and `reachPoint`.
- Server: the Finish faces thread. It marks each field with its pick in `with_operation_steps`, accepts the linked `depthBelow` and `reachPoint` values, and resolves them in planning (`job.rs` reach, the trace depth).
