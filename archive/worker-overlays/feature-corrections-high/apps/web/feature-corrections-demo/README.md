# Feature corrections: isolated component, demo and host protocol

`apps/web/src/ui/feature-corrections.js` (+ `.css`) is the Corrections section of
the feature/operation inspector. It reads `createFeatureEdits().describe()`
descriptors and sends `apply()` intents through host callbacks. It holds no
project copy and no store; it holds only drafts.

| File | Role |
| --- | --- |
| `apps/web/src/ui/feature-corrections.js` | Component. No imports. Host API: `createFeatureCorrections`, `contextKeyFor`. |
| `apps/web/src/ui/feature-corrections.css` | Styles scoped to `.fc`. Uses host tokens (`--accent`, `--line`, …) with the approved values as fallbacks. |
| `feature-corrections-demo/index.html`, `demo.js`, `demo.css` | Host stand-in: list, inspector slot, scenario buttons. |
| `feature-corrections-demo/fixture.js` | Real `ProjectStore` + `createFeatureCatalog` + `createFeatureEdits` from the frozen snapshot. |
| `feature-corrections-demo/tests/*.test.mjs` | Node built-in tests against the real API. |

## Run

The demo imports the frozen backend from `/.cache/feature-corrections-context/`,
so serve the **repository root**, not this folder:

```sh
nix develop -c python3 -m http.server 8765 --bind 127.0.0.1
# open http://127.0.0.1:8765/apps/web/feature-corrections-demo/
```

Focused tests (no dependencies, no browser):

```sh
nix develop -c node --test 'apps/web/feature-corrections-demo/tests/*.test.mjs'
```

### Native boundary

No native engine artifact is available here. The fixture's `validateNative`
returns a correctly stamped `{stamp, candidateFingerprint, unavailableReason}`,
so applied edits come back `unresolved` with that reason, and the panel says
"Saved without machining evidence". One test renders `native_checked` using a
**protocol fixture** modeled on the backend's own test. It exercises the
transaction gate and the copy only; it is not engine evidence.
`feature-edits.native.test.mjs` (which needs `CHIPWISE_FEATURE_ARTIFACT`) was
not run. Nothing here establishes export approval, collision clearance or
physical machining, and the panel never claims any of those.

## Host integration (pull only)

```js
import { createFeatureCorrections, contextKeyFor } from "./ui/feature-corrections.js";
// index.html: <link rel="stylesheet" href="./src/ui/feature-corrections.css">

const editor = createFeatureEdits({ store, getCatalog, getSetupId, validateNative });
const corrections = createFeatureCorrections({
  describe: (target) => editor.describe(target),          // required, host-owned
  apply: (intent) => editor.apply(intent),                // required, host-owned; resolve to apply()'s result
  context: () => contextKeyFor({                          // required: identity of the edit context
    document: store.document, catalog: getCatalog(), setupId: getSetupId() }),
  label: (kind, id) => nameOrNull,                        // optional; kind: "feature" | "region" | "operation"
  onApplied: (result, { target, action }) => {},          // optional; the store has already notified
  onSelect: (target) => {},                               // optional; enables "Open the new hole/region"
                                                          //   and links to items with unfinished drafts
  onChange: (kind) => {},                                 // optional observer ("value" | "structure")
});
// corrections: { show(target), mount(slot), unmount(), dispose() }
```

In `featureInspector` / `operationInspector`, replace the Corrections placeholder
with an empty slot, then bind it after the inspector renders:

```js
// views.js: inside the inspector's panel-body
html`<div data-fc-slot></div>`

// app.js, every time the inspector renders (including skipped identical renders):
corrections.show(target);                                 // cheap; describes only when needed
corrections.mount($("insp").querySelector("[data-fc-slot]"));
// when the inspector shows something without corrections:
corrections.unmount();
```

Targets are durable IDs only: a feature `{featureId}`, an operation
`{operationId}`, a manual region `{regionId}`, and `{}` for a "Missed
something?" entry that offers only the add actions. Never use array indexes.

`mount(el)` on the same element repaints only if state changed. On a new element
it attaches delegated listeners and repaints from state: the draft and its
values come back. If the host's own re-render removed the focused input of
this panel, and focus has not moved anywhere else since, the same input and its
caret are focused again, but only when the new slot shows the same item and the
same draft. Another item's parked draft with the same field is never focused,
and the claim ends at that remount. If the user moved focus elsewhere, including
clicking empty space, it is left alone. Typing patches small live regions in
place and never asks the host to render.

### Update and refresh protocol

Tokens are opaque strings, new on every `describe()`, and the editor keeps only
the last 32. The component therefore describes only when `context()` or the
target changes, and **an open draft always keeps the token it was opened with**.
Nothing rebinds, re-tokens or replays a draft. `context()` names exactly what the
backend checks on apply: the store document object, the catalog object and the
setup ID. `contextKeyFor` maps those object identities to a string. Pass the
same catalog object that `createFeatureEdits` sees; a fresh wrapper per render
would look like a context change every time.

| Event | What the host does | What the component does |
| --- | --- | --- |
| Ordinary redraw (playhead, hover, workspace switch, DOM rebuild) | `show(target)` + `mount(slot)` | Same target and same `context()`: no `describe()`; the draft, its token, values and focus are kept. |
| Selection change | `show(newTarget)` | Each target keeps its own draft. Drafts and undismissed receipts are never evicted; a note names items with unfinished corrections. A result in flight settles on its own target, never on the visible one. |
| Real context change (`transact`, undo/redo, reopen, re-recognition, setup change) | `show(target)` | Describes again. An open draft goes **out of date** at once: values visible but locked, Apply disabled, **Refresh** or **Discard** offered. |
| Backend `STALE_EDIT` (for example the token was evicted) | none | Same out-of-date state. Never retried automatically. |
| User presses Refresh, or starts a correction | none | The only moments a new token is bound. Refresh retires the old values (shown as "Not applied", for reference) and reopens the same action with current values. Submits nothing. |
| Apply in flight | none | One apply at a time. Duplicate submits are refused, Cancel is disabled (the edit can't be withdrawn), and a context move during apply makes any refusal stale. |
| Applied | (store already notified) | Receipt with scoped validation; re-describes; `onApplied`. |
| Context changes after a receipt (Undo, another edit, a subscriber's own commit later) | `show(target)` | The receipt is kept but becomes historical ("Earlier: …"): no Undo instruction, no "Open the new …" link, and it says the project has changed since. |

### Escape and Cancel

Escape closes an open Rectangle or Paste panel first; what was typed in it
stays and is there when the panel reopens. A draft with any entry, including
Rectangle or Paste values not yet used, is never discarded by Escape; the
footer says to use Cancel. When the panel handles Escape this way it stops the
event, so the host doesn't also deselect. A form with nothing entered (a Reset
shortcut's preset doesn't count as an entry) closes on Escape. Cancel (Discard
when out of date) is the explicit discard.

### Intents

`apply({ token, action, values })` receives the bound token and only:

* required values,
* newly filled optional values,
* values changed from the descriptor's current `value`.

Unchanged prefilled values are never sent, so opening "Correct this hole" and
changing the diameter does not turn center, depth or tool into user overrides.
Clearing every inner boundary sends `holes: []` explicitly. Exit clearance is
offered only while the bottom is "Through"; for a new through hole it is marked
"needed to generate a through hole" without blocking Apply. Tools are chosen
from the project's saved tool snapshot only; an existing value outside it is
shown as "not in this project's library", and no free-text ID can be typed.

### What is shown

* Recognition: a read-only, frame-free summary (diameter, depth, bottom).
  Recognition positions are model coordinates the component can't convert, so
  location and axis are never shown next to setup-coordinate inputs. The host's
  geometry summary owns converted positions.
* Your intent: entered geometry and your values, with the detected value beside
  each. The shortcut says "Reset to detected", or "Clear your value" when nothing
  was detected.
* Unavailable actions: a plain requirement and next step per action, with the
  backend's own wording behind "Details". The panel never guesses which part of
  a requirement failed.
* Applied: `native_checked` → "Native checks ran for this edit", `unresolved` →
  "Saved without machining evidence", `intent_only` → "Saved as intent only".
  Each shows the backend reason and scope, and "Not export approval and not a
  physical machining check". The descriptor's editor-wide latest validation is
  not shown as another item's status.
* Receipts state only what the apply result and `context()` prove: saved, and
  the project revision when the result arrived. That revision can already include
  a change a store subscriber made during the commit. Undo is the host's
  whole-history Undo, so the copy is conditional: "Undo reverts the latest
  project change; if nothing else has changed since this correction, that is
  this one." Once the context moves on, the receipt is historical (see above).
* Suppression: the whole operation stops making toolpaths. There is no
  unsuppress action; Undo is the only way back, under the same condition.
* Unavailable selection: a plain title, next step and the backend reason.
  "Check again" appears only where repeating can help (setup, source, read
  failure). A failed `describe()` says "Couldn't read this selection; nothing was
  changed", which is distinct from a failed apply (`HOST_ERROR`, outcome unknown).

`__testing` is exported for the focused tests only and is not host API.

## Known limits

* A draft parked on one item keeps its original token. If the host describes 32
  or more other selections before it is applied, the backend has evicted that
  token and Apply reports `STALE_EDIT`; the user refreshes explicitly.
* The panel does not show whether an operation is currently suppressed: the
  descriptor doesn't carry that fact, and it is not inferred. The host's
  operation list already shows excluded operations.
* The boundary preview and its checks (crossing edges, islands outside the
  boundary, zero area) are local hints. Bulge values are sent unchanged.
* "Open the new …" uses `featureId` for `add-hole` and `regionId` for region adds,
  because apply results echo the original target's other IDs.
