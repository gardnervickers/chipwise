# 3+2 Roughing angles: UI spec for the workbench

Issue #229. This spec is for whoever builds the control in the new workbench. The server side is on `claude/project-thread-vylp4a`.

## What the user does

On a Wavefront roughing operation, the user picks the angles it roughs from, for example A0, A90, A180 and A270 on the PM728. The operation then roughs from each angle in turn, against the stock the earlier angles left. It stays one operation, with one toolpath in the tree and one span on the simulation timeline.

## Where it lives

The control goes in the operation's Tool direction step, which is where the single-orientation "Tool orientation" control already sits. Offer it only when the job's machine has rotary axes: `machine.rotaryAxes` is non-empty, for example `["A"]` on pm728vt. Hide it on a 3-axis machine.

## The setting

- Client key: `orientations`. It is a toolpath setting on the Wavefront roughing kind (`adaptive_experimental`), listed in that kind's schema with `widget: "orientations"`, value kind `Orientations` and input type `compound`. Its label is "Angles" and its tier is Panel.
- Value: an ordered list of orientations, each in the same shape as an operation's `orientation`:
  - `{"kind":"rotary","a":90}`, with optional `b` and `c` on a 5-axis machine; or
  - `{"kind":"tool_axis","axis":[x,y,z]}`.
  - List order is cutting order.
- Unset or empty means the ordinary single-orientation roughing.
- Save it with the usual op PATCH, `{"params":{"orientations":[...]}}`. Clear it with `{"reset":["orientations"]}`. The server refuses a list it cannot read, with a sentence starting "Orientations cannot be read". The cap is 256 entries.

## Suggested control (4-axis first)

- A row of angle chips for the machine's rotary axis, such as "A0 A90 A180 A270", each removable, plus "+ angle", which takes a number in degrees. Quick presets: "4 sides (0/90/180/270)" and "2 sides (0/180)".
- Chips can be reordered by dragging, since order is cutting order.
- Optional: check each angle as it is added by calling the existing `POST /api/jobs/{id}/ops/{op}/axis-preview` with `{"orientation":{"kind":"rotary","a":N}}`. It returns `inTravel` and `codes`, so an angle the machine cannot reach can be flagged on its chip.
- For 5-axis, each chip can be set the same way as the existing orientation picker (angles or from selection). That can come later; the PM728 only needs A.

## What comes back after planning

- The operation's outcome has `visits` (the visit ids in order). It also has `visitNotes` for any angle that cut nothing or could not plan, as `{visit, status, reason}`; show these as one plain warning line each, for example "A270: no stock reachable". `stockLeft` is the usual one-line warning.
- `operation.readouts.visits` lists `{id, orientation, rotaryIndex}` for each angle, so the inspector can show "4 angles: A0 A90 A180 A270" with per-angle times later.
- The toolpath endpoint returns one entry under the operation's id with every angle's moves joined. The simulation timeline has one span for the operation. Posted files name each angle "<operation> at A90".
- Visit outcomes carry `visitOf: <operation id>`. Skip them when drawing the operation list; the folded parent outcome is the row.

## Coming next (slice 2)

There will be an "Automatic" choice: the server picks the angles by removable stock, and the chips show the chosen angles, which the user can pin or remove. The same `orientations` list will hold the chosen angles, and a flag will say they were chosen automatically. The UI contract above stays the same.
