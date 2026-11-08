# STEP import panel: host API

`apps/web/src/ui/step-import-panel.js` and `step-import-panel.css`. A native-DOM component with no
dependencies, not yet wired into the app. It shows host-owned import state and emits **intents**.
It holds no authority.

The panel never creates a `createStepImportClient`, `ProjectStore`, worker or session. It never
reads file bytes and never retains result objects, buffers or stores. The host owns all of these,
as described in [Host responsibilities](#host-responsibilities).

Backend reference: `packages/browser-compute/step-import.js` (approved R2 candidate, see its API
handoff). Results are `choose_part`, `extracted`, `ready` and `unplannable`. Rejections are
`AbortError` (stale/cancelled) or coded errors.

## Mounting

```js
import { createStepImportPanel, summarizeStepImportResult } from "./ui/step-import-panel.js";
// <link rel="stylesheet" href="src/ui/step-import-panel.css">

const panel = createStepImportPanel({ onIntent: (intent) => host.handle(intent), label: "STEP part" });
container.append(panel.element);
panel.update(hostState);      // → { accepted: true } | { accepted: false, reason, detail? }
panel.state;                  // copy of the last accepted state
panel.drafts;                 // { bodyKey, displayName, libraryId }, UI drafts only
panel.destroy();              // removes the element; later updates/intents are ignored
```

`createStepImportPanel({ onIntent, document?, label? })`: `document` defaults to
`globalThis.document`. `label` is the section's accessible name.

## State: what the host passes to `update()`

Send the **whole** state every time. `update` takes a structured-clone snapshot, so later host
mutation doesn't leak in.

```js
{
  epoch: 12,                    // required. Non-negative integer, the host's import epoch.
  phase: "empty" | "working" | "choose_body" | "extracted" | "ready"
       | "unplannable" | "error" | "cancelled" | "reselect",
  progress: { stage, completed?, total? } | null,   // phase "working" (stage required)
                                // stage: "hashing" | "parts" | "extracting" | "planning"
  source: {                     // null in "empty"/"reselect"
    filename: "bracket.step",   // display only
    byteLength: 48213,          // optional
    contentHash: "sha256:<64 hex>" | null,   // null until hashed
    selectedPart: "2" | null,   // backend part ID (String), set once a body is extracted
  },
  bodies: [{ part: "2", name: "Plate" | null, faces: 40 | null }],  // backend parts list for this source
  extraction: { faces, features, families: [{ family, count }], unclaimedFaces,
                missingMeshFaces, issues, bindingStrength, reportsSupplied: [] } | null,
  library: { status: "available", options: [{ id, label, machine?, tools?, sample? }] }
         | { status: "loading" }
         | { status: "unavailable", reason: "truthful host reason" },  // send with every state
  attempt: { status: "cancelled" | "failed", code?, message? } | null, // last prepare, extraction still current
  prepared: { sourceHash, part, libraryId, machine, tools, setups, operations, fixtures,
              outcomes: [{ status, count }], skipped, warnings, adopted } | null,
  error: { stage?, code?, message } | null,   // phases "error" and "unplannable"
  retry: { available: boolean, reason? } | null,   // phases "error"/"cancelled": can the host re-inspect?
  reopen: { expected: { filename, contentHash, selectedPart },
            status: "needed" | "checking" | "mismatch" | "matched",
            offered?: { filename, contentHash? } } | null,
}
```

`summarizeStepImportResult(result, { libraryId })` turns a backend result into the `source`,
`bodies`, `extraction`, `prepared` and (for `unplannable`) `error` slices. It returns plain data
only, with no bytes, buffers, catalog, store or bindings. Hashes come back lowercased and part IDs
as strings.

### Mapping from the backend client

| Backend event | Panel state |
|---|---|
| `onState` running `hashing`/`parts` | `working`, `progress.stage` the same; `source` has `filename`, no hash yet |
| `inspect` → `choose_part` | `choose_body` with `bodies`, `source.selectedPart: null` |
| `onState` running `extracting` | `working` + `extracting` |
| `inspect` → `extracted` | `extracted` |
| `prepareProject` running `planning` | `working` + `planning` (+ `completed`/`total` from worker progress) |
| `prepareProject` → `ready` | `ready` with `prepared` (`adopted:false` until the host swaps it in) |
| `prepareProject` → `unplannable` | `unplannable` with `error`; extraction stays current |
| prepare rejected with a coded error, extraction still current (`LIBRARY_REQUIRED`, `RESULT_MISMATCH`, …) | `extracted` + `attempt: { status: "failed", code, message }` |
| prepare cancelled (`client.cancel()`; the extraction survives) | `extracted` + `attempt: { status: "cancelled" }` |
| inspect rejected with a coded error, or `STALE_EXTRACTION` | `error` with `error.stage` and `retry` |
| inspect cancelled | `cancelled` with `retry` |
| any `AbortError` from a request the host already superseded | **nothing**: drop it, never map it to a phase |

### What `update()` refuses

On refusal the previous display is kept.

- `stale-epoch`: `epoch` is lower than the last accepted state's. Equal epochs are accepted, for
  example progress ticks.
- `invalid-state` with a `detail`:
  - unknown phase or stage, or a malformed hash;
  - `choose_body` with fewer than two bodies, or with duplicate part IDs (normalized with
    `String`);
  - `extracted`/`unplannable`/`ready` without `source.contentHash` and `selectedPart`;
  - a `selectedPart` that isn't among `bodies`;
  - `ready` whose `prepared.sourceHash`/`part` differs from `source`;
  - `reselect` without `reopen.expected.contentHash`, or a mismatch without `offered`.

A cancelled or retired completion therefore can't show a false "Prepared": its epoch is old, or
its result names another source or body. This is a backstop. **The host must still drop superseded
results before calling `update`.**

## Intents: what `onIntent` receives

Intents are frozen objects. Each carries the `epoch` of the state it was made against, and every
source-bound intent also carries the source identity. **The host accepts an intent only if its
`epoch` equals the host's current epoch and its `sourceHash`/`part` match the host's current
source.** Otherwise it refuses and does nothing. The panel emits each command kind at most once per
accepted state, so double activation can't queue two prepares. Any `update()` re-arms it.

| `type` | When | Fields |
|---|---|---|
| `file` | A valid file was picked or dropped | `purpose: "import" \| "reselect"`, `via: "picker" \| "drop"`, `file` (the `File`), `expected` (reselect only: `{ filename, contentHash, selectedPart }`) |
| `choose-body` | "Inspect this body" after an explicit radio choice | `sourceHash`, `part`, `bodyKey` |
| `prepare` | "Prepare setup" / "Prepare again" | `sourceHash`, `part`, `bodyKey`, `libraryId`, `displayName` (string or `null`) |
| `cancel` | Cancel button or Escape while `working` or reselect `checking` | `stage` |
| `retry` | "Try again" in `error`/`cancelled` when `retry.available` | `sourceHash` (or `null` before hashing), `part` (or `null`) |
| `change-body` | "Choose another body" (multi-body, `extracted`/`unplannable`) | `sourceHash` |
| `open-prepared` | "Open in workspace" in `ready` (when not `adopted`) | `sourceHash`, `part` |
| `start-over` | "Start a new import instead" in `reselect` | `expectedHash` |

`bodyKey = stepBodyKey(contentHash, part)` is an opaque, source-qualified identity (exported).
Compare `sourceHash` and `part` rather than parsing it. Body **names** from the STEP file and the
user's **`displayName`** are display only. Never use them as identity. Face row IDs never appear.

File validation happens in the panel and produces no intent. Feedback goes to a `role="alert"`
line:
- zero files dropped;
- more than one file;
- an extension other than `.step`/`.stp` (case-insensitive);
- a zero-byte file.

The panel does not read the file. Hashing and parsing are the host's (backend's) job.

## Drafts

Drafts are panel-local UI values, never authority. They are validated again when an intent is
built.

- **Body choice** (`bodyKey`). Nothing is preselected and the first body is never guessed. A radio
  event whose key isn't a body of the *current* source is ignored (stale DOM, a different source).
  The draft clears when the source hash changes.
- **Name** (`displayName`). Kept across harmless renders: progress ticks, library list changes and
  re-sent identical state. The field node, focus and caret survive rebuilds. Clears when the source
  hash or the selected body changes, and on `empty`.
- **Library** (`libraryId`). Not source-bound, so it survives a new file. Never defaulted, even
  with one option. Dropped when the host stops offering it, or when `library` is `unavailable` or
  missing. Kept while `loading`.

## Host responsibilities

The host owns all of the following:

- **Import and bytes.** It owns one `createStepImportClient` per session, plus `File` reading,
  the source bytes' lifetime for this browser session, and `cancel`/`dispose`. It maps the
  client's `onState` and results to panel state as in the table above. It drops `AbortError`s
  and any completion from an epoch it has left.
- **Epochs.** Bump the epoch on every accepted action: file, body choice, prepare, cancel, retry,
  change-body, start-over and reopen. Check every intent's epoch and source before acting.
- **Library.** Declare libraries truthfully. Pass `unavailable` with the real reason when there is
  none. Never substitute the sample tool library or vise silently; a sample library must be
  offered with `sample: true`. On `prepare`, resolve `libraryId` to an explicit
  `{ machine, tools, … }` snapshot for `prepareProject`. The backend clones it and refuses missing
  libraries with `LIBRARY_REQUIRED`.
- **Adoption.** On `open-prepared`, swap the prepared `store`/`bindings`/detection into the
  session and viewport atomically. Retire the old simulation, held gestures, workers and archives.
  Then send `prepared.adopted: true`. Prepared is **not generated**: `store.generated` is `null`.
  Toolpaths, checks and any export exist only after the workspace's normal Generate. The panel
  offers no generate, export, save or download.
- **Replacement.** Decide whether a `file` intent may replace a current or unsaved project, for
  example by asking for confirmation first.
- **Reopen.** Saved project JSON carries the source SHA-256 and part, not the bytes. On reopen,
  show `reselect` with `reopen.expected`. Hash the offered file (the backend's `inspect` does
  this) and compare. Show `mismatch` with `offered`, or continue extraction with
  `reopen.status: "matched"`, which shows "Matches saved project" only while the source hash
  equals `expected`. Never claim the project file contains the STEP.
- **Workspace concerns.** Budget, worker admission, face picking and identity, and setup/fixture
  handling all stay with the workspace.

## Units and scale

The panel makes no unit or scale claim. It shows counts (faces, features, setups, operations,
tools) and never a dimension, a unit or a "millimetres" label. It does not infer units from file
names, body names or the user's name, and it computes no scale. Text containing lengths appears
only when it comes from the host or backend, such as an error `message`.

A native unit audit found that some valid STEP length units, or missing unit context, can be read
as millimetres at the wrong scale. The backend owner is adding qualification metadata and a policy
to reject unknown units. Until both exist:

- **Real imports are not accepted yet.** Accepting real native imports through this panel waits
  for that backend unit proof and for the later host integration. Nothing here guarantees that
  every STEP unit is supported.
- **Unit rejections use the existing states.** A refusal from the backend maps onto the existing
  `error` state (with `error.stage`, `code`, `message` and `retry`). A refusal at planning maps onto
  `unplannable`. The contract does not change.
- **A units field needs host verification.** If a verified-units display is added, it must be a
  host-supplied field that the host has verified against backend metadata. Don't add one until
  that metadata exists.

## Accessibility and keyboard

- Every control is a native element: buttons, radios in a `fieldset`/`legend`, a labelled
  `select` and a text `input`. The hidden file input is triggered by the visible "Choose STEP
  file…" button.
- Escape cancels while busy.
- Phase changes are announced through a polite live region. Steps carry `aria-current="step"` and
  visually hidden state text. Progress is a `role="progressbar"` with `aria-valuenow` when the
  total is known, and indeterminate otherwise.
- If a control the user was on disappears in a phase change, focus moves to the panel title
  (`tabindex=-1`).

## Styling

All selectors are scoped under `.sip`. Tokens are `--sip-*` copies of the approved workspace
values from `apps/web/src/styles.css`, so the panel matches standalone and does not read or
redefine host globals:
- ink for the main action;
- blue for focus and selection;
- teal for a done step, a matched source and the drag-over highlight;
- amber for attention.

`prefers-reduced-motion` disables the indeterminate bar animation.

## Checks

```sh
nix develop -c node --test apps/web/tests/step-import-panel.test.mjs
```

The tests use `tests/step-import-dom-fixture.mjs`, a small DOM without parsing or layout. They
cover node identity, events, focus and intent/state logic. They don't cover trusted-browser
`File`/drag behaviour or layout; that needs the browser review of `step-import-demo/`.
