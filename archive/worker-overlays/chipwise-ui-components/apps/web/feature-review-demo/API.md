# Feature review panel: API

Module: `apps/web/src/ui/feature-review-panel.js`. Styles: `apps/web/src/ui/feature-review.css`
(`cw-feature-*` classes only).

```js
renderFeatureReviewPanel(vm) -> string          // HTML; pure; stateless between renders
bindFeatureReviewPanel(host, onIntent) -> unbind // delegated click / input / change / submit on host only
```

- **Data it uses:** only what the owner passes in. No imports; no access to globals, the store,
  compute, the viewport or the detector.
- **Attributes:** controls use `data-cw-*` attributes, and every control has a `data-fk`.
- **Escaping:** every label, key, id, value and reason is HTML-escaped.
- **Not decided here:**
  - recognition or classification;
  - remapping of source rows;
  - validation of native geometry;
  - checks for freshness or revision;
  - edit commands.

Those belong to the owner and to `packages/project/feature-edits.js`.

## VM

The owner passes the catalog and project-evidence objects through unchanged. It adds only display
labels and view state.

```js
vm = {
  catalog,           // createFeatureCatalog(...) result as is (rawAnalysis is not read)
  provenance,        // owner text, e.g. "Frozen plate recognition fixture; not a live re-extraction"
  labels,            // optional { [sourceFeatureKey]: { label, detail? } }; the fallback is "<family> <id>"
  projectEvidence,   // projectFeatureEvidence(document, catalog) result as is, or null when unavailable
  selection,         // null | { kind: "sourceFeature" | "sourceFace", key } | { kind: "projectFeature", featureId }
  view: {
    filter,          // "all" | "review" | "unclaimed" | "authored"   (default "all")
    query,           // search text (default "")
    action,          // id of the open action form, or null
    draft,           // null | { token, action, raw, submitted? }   (see "Drafts")
  },
  edits,             // see "Edits"; null = no feature-edit capability supplied
  rerun,             // null | { available, reason? }   owner's full selected-part re-detect capability
}

edits = { state: "loading" }
      | { state: "unavailable", reason }
      | { state: "ready", descriptor }          // featureEdits.describe(target), verbatim
      | { state: "applying", descriptor }       // an apply is in flight: submit is disabled
      // optional on any state: result = featureEdits.apply(...) outcome, verbatim, to display
```

The `descriptor` follows the published `packages/project/feature-edits.js`. Its shape:

```js
{ version: 1, target, token,             // token: opaque string, or null
  facts, corrections, limitations,       // corrections may carry scope: "feature" | "operation"
  actions: [{ id, label, available, reason, fields: [{ key, label, type, required, unit?, value?, options?, min? }],
              affectedFeatureIds?, affectedRegionIds? }],
  validation?,                           // e.g. { status: "not_validated" }
  unavailable? }                         // { code, reason } when describe() could not build a context
```

The panel renders all of these exactly as given. It never renames a domain key and never adds an
action of its own.

## Intents

```js
{ type: "select", target: { kind: "sourceFeature", key, id } }   // id: the source string id
{ type: "select", target: { kind: "sourceFace", key, id } }      // id: number or string, type preserved
{ type: "select", target: { kind: "projectFeature", featureId } }
{ type: "clearSelection" }
{ type: "view", patch: { filter } | { query } | { action } }      // view state only; action: id | null
{ type: "draft", token, action, raw, submitted? }                 // form view state, see "Drafts"
{ type: "edit", payload: { token, action, values } }              // the domain payload, see "Forwarding"
{ type: "rerun", scope: "full_selected_part" }                    // owner capability, not a feature edit
```

What the panel does not emit:
- **No intent when nothing changes:** re-selecting the selected row, or choosing the active filter.
- **No `edit` when it cannot succeed:**
  - the descriptor or its token is missing, or edits are not `ready`;
  - the action is unavailable;
  - a field has an unsupported type;
  - any required or typed value fails to parse. A failed parse emits
    `{ type: "draft", ..., submitted: true }` instead, so the errors render.
- **Forged events are refused the same way.** Bind re-checks the attributes it rendered.

## Source binding

- **Durable token = the catalog `key`.** It is `canonicalJson([scopeKey, kind, id])`, which embeds
  the source SHA, part, loader, binding metadata and extractor identity. Selection matching and
  `select` intents carry it exactly. Before applying a `select` intent, the owner must check the
  key against its current catalog. A key from another binding means the source changed; that is
  the owner's invalidation, and nothing is remapped.
- **Typed ids.** Face ids keep their source type: `6` and `"6"` are different ids. Rows carry
  `data-cw-id` and `data-cw-id-type`, and bind rebuilds a number only when it round-trips as a safe
  integer. Row position, triangle rows and mesh order are never used as ids.
- **Duplicates are ambiguous.** A source id that appears more than once (features or faces) renders
  as "duplicate source ID · ambiguous". It cannot be selected, and a selection whose key matches
  several rows selects none of them and says so. A selection whose key is not in the catalog says
  the source item was not found.
- **Evidence and accounting stay visible:**
  - **Incomplete evidence:** a feature with unresolved face references shows "identity resolved ·
    source evidence incomplete".
  - **Not supplied:** missing reports (refused, unexplained, unproved), loops and regions read
    "not supplied", never 0 or a pass.
  - **Unclaimed faces** read "no supplied feature relation".
  - **No proof:** recognition is stated not to be independent proof, machining or check completion.
- **Three provenances in separate groups:**
  - Source recognition, from `catalog.features` and `catalog.faces`;
  - In the source file, from `catalog.sourceExistingAnnotations`;
  - Authored in this project, from `projectEvidence` entries with `origin: "manual"`.

  For detected project entities, the panel shows a "project binding" line on the source row they
  resolve to uniquely. Entities that don't resolve uniquely are listed with their binding status.

## Edits

- **When to call `describe`.** The owner calls `featureEdits.describe(target)` only when the
  selection, the source binding or the document revision changes. Never call it on every paint,
  progress tick or job-status render: each call issues a new token.
- **Building the target.** The owner builds `target` from the selection, using durable or source
  ids only. For example: `{ sourceFeatureId }` for a source feature, plus `featureId` when the
  owner knows the bound project entity; `{ featureId }` for a project feature.
- **What the panel shows from the descriptor:**
  - **Unavailable descriptor:** `unavailable: { code, reason }` (with `token: null`) is shown as
    "Edits unavailable (code): reason", and nothing can be submitted.
  - **Facts:** read-only, tagged `source` or `user`.
  - **Corrections:** each value with its origin (`auto`, `tool`, `user` or none); its `scope`
    (feature or operation) when given; the automatic value when given; and whether it can be reset.
  - **Actions:** every action is listed. Unavailable ones (split, merge, BRep edits, a targeted
    rerun, or a `correct-hole` on a grouped or shared target) stay visible, disabled, with the
    descriptor's reason. The panel never decides availability itself. An available action opens a
    form built from its `fields`.
  - **Affected targets:** when an action carries `affectedFeatureIds` or `affectedRegionIds`, the
    panel says it "applies to the whole operation and every target it covers" and lists those ids.
    `suppress-operation` suppresses that entire operation. It is not a source-feature or BRep
    suppression.
  - **Validation:** `descriptor.validation` and `result.validation` are shown as supplied (see
    "Validation" below).
- **Field types and how they parse:**

| `type` | Control | Parsed into `values[key]` |
|---|---|---|
| `number` | text input | a finite number, within `min`/`max` when given |
| `point2` | two inputs (X, Y) | `[x, y]`, both finite |
| `ring` | textarea, one `x, y` or `x, y, bulge` per line | `[[x, y] or [x, y, bulge], …]`, at least one vertex |
| `rings` | textarea, rings separated by a blank line | `[ring, …]`; empty text = `[]` |
| `select` | select over `options` | the option's value with its type (options may be scalars or `{ value, label }`) |
| `tool-id` | select over `options` when an options array is given, else a text input | the saved tool id string |
| `text` | text input | the string |

  - **Empty fields:** optional ones are left out of `values`. Required ones are errors, except
    `rings`, where an empty text means no inner rings (`[]`).
  - **Empty choice lists:** a `select` or `tool-id` with an empty `options` array shows "No choices
    offered" or "No saved tool IDs in the project snapshot". When optional it is left out; when
    required, the action cannot be submitted.
  - **Unknown field type:** shown as unsupported, and that action cannot be submitted.
  - **Tool choices are saved snapshot IDs.** The panel never calls one compatible: suitability is
    decided by the native engine.
  - **No prefilled clearance:** a field without a `value` (e.g. `exit_clear_mm`) renders empty; a
    previous clearance is never reused.
  - **What these checks are for:** they only stop malformed UI intents. Native geometry validation
    stays with `featureEdits.apply`.

## Validation

`result.validation` (from `apply`) and `descriptor.validation` are shown word for word, with status,
scope, operation ids and reason.

| `status` | Shown as | Meaning stated |
|---|---|---|
| `native_checked` | Native-checked | Native checks ran on the edited operations within the stated scope (`selected_setup_ordered_prefix`: the selected setup's operations in order, up to the edited ones). Not export permission, whole-program approval, independent proof or physical acceptance; a fresh full generation and the export gate still apply. |
| `unresolved` | Unresolved | Saved as intent without native machining evidence. The reason says why: a missing tool or through clearance, a blocked predecessor, unsupported generation, or a native refusal. |
| `intent_only` | Intent only | Saved as intent; no native check applies (e.g. operation suppression). |
| `not_validated` | Not validated | No edit has been validated for the current document. |
| anything else | Unrecognised status | Treat as unknown. |
| missing | Validation not reported: unknown | Never read as checked. |

`status: "applied"` is reported as "Saved to the project as intent". It means only that the intent
was stored. The full generation and export gates stay with the owner.
- **Re-detect.** "Re-detect whole part" comes from `vm.rerun` and emits
  `{ type: "rerun", scope: "full_selected_part" }`. It is never a feature-edit command, and the panel
  never claims a scoped or partial rerun.

## Forwarding: owner wiring

`featureEdits.apply` is async. While it runs, the owner shows `edits.state: "applying"`, which
disables submit, and also ignores further `edit` intents with its own pending flag. A second click
can arrive before the next render.

```js
let applying = false;
const refreshDescriptor = () => {             // on selection, source or revision change only
  view.edits = { state: "ready", descriptor: featureEdits.describe(targetFromSelection()) };
};
const unbind = bindFeatureReviewPanel($("feature-review"), async (intent) => {
  if (intent.type === "edit") {
    if (applying) return;                     // duplicate submit while pending
    // Normal caller freshness handling first, e.g. refuse while a generation is pending.
    applying = true;
    view.edits = { ...view.edits, state: "applying", result: undefined };
    render();
    let result;
    try { result = await featureEdits.apply(intent.payload); }   // ONLY the nested payload, unchanged
    finally { applying = false; }
    if (result.status === "applied") view.draft = null;          // keep the draft on refusal so it can be fixed
    refreshDescriptor();                       // a success consumes the token; a stale refusal needs a fresh one
    view.edits = { ...view.edits, result };    // the result stays visible next to the fresh descriptor
    return render();
  }
  if (intent.type === "draft") { view.draft = { token: intent.token, action: intent.action, raw: intent.raw, submitted: intent.submitted }; return; }
  if (intent.type === "view") { Object.assign(view, intent.patch); if ("action" in intent.patch) view.draft = null; return render(); }
  if (intent.type === "select") { /* check the key against the current catalog, then */ ws.select(...); refreshDescriptor(); return render(); }
  // clearSelection, rerun: owner capabilities
});
```

- **Drafts after a refusal:** a refreshed descriptor has a new token, so the kept draft no longer
  matches it and the form shows the descriptor's values. To carry the typed text over, the owner
  may re-key the draft to the new token. That is a view decision; nothing is re-submitted.
- **No fresh descriptor:** if the owner can't build one (`describe` threw, or nothing is
  selected), it sets `edits: { state: "unavailable", reason, result }`.

`token` is the descriptor's opaque string, copied unchanged. The panel never builds, parses or
stores tokens, and never serialises source or revision context into the payload.

## Drafts

Draft form values live in the owner's view state, not in the component.

- **What a `draft` intent carries:** every edit to a field emits `{ type: "draft", token, action,
  raw }`.
  - `raw` holds the raw strings of every field in the open form: `{ [key]: string }`, or
    `[x, y]` strings for `point2`. Invalid intermediate text such as `"-"` or `"1."` is kept as
    typed.
- **How the owner stores it:** set `view.draft` to the intent's `token`, `action`, `raw` and
  `submitted` fields, without scheduling a render. The DOM already shows the text.
- **Survives re-renders.** Any later re-render, for example a progress tick, renders the same raw
  text from `view.draft`. A `keep()` that replaces `innerHTML` therefore keeps the values, and
  keeps focus through `data-fk`.
- **Ignored when stale.** A draft is used only when `draft.token` and `draft.action` match the
  descriptor's token and the open action. A new token, after a selection or revision change, shows
  the descriptor's values. The owner should also clear `view.draft` when the open action changes.
- **Parsing is separate from drafts.** The render shows parse errors for fields that are filled
  in, and for every field once `submitted` is set. Only a successful submit produces the typed
  `values` of an `edit` payload.

Limit: replacing `innerHTML` while someone types keeps the value and focus. The caret position may
move to the end of the field.
