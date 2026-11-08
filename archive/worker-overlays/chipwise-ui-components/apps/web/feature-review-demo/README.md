# Feature review panel: fixture demo

A standalone page for `src/ui/feature-review-panel.js`. The API is in [API.md](API.md).

- **Real data:** the recognition facts come from `plate.feature-catalog.json`, the frozen catalog
  that `createFeatureCatalog` produced over the repository's plate recognition fixture.
  - **Contents:** 9 features, 14 faces, 6 of them unclaimed.
  - **Binding:** declared loader version only, with no artifact identity.
  - **Reports:** refused, unexplained and unproved are not supplied.
  - **Limits:** it is not a live re-extraction, and it makes no claim about machining or proof.
- **SYNTHETIC data:** everything labelled SYNTHETIC is added by `demo.js` to show review cases: a
  duplicate source ID, an unresolved face reference, and project bindings. The real catalog file is
  never changed.
- **Edit descriptors** are SYNTHETIC stand-ins in the shape of the published
  `packages/project/feature-edits.js` `describe()`, for a project with no operations and no saved
  tools. Their action labels, unavailable reasons and limitations mirror that source. There is no
  backend, so edit intents are only logged and nothing is applied. A new token is issued only when
  the selection changes.
- **Result examples:** the "SYNTHETIC apply() result example" knob shows how each `apply()`
  outcome is displayed: native_checked, unresolved, intent_only, missing validation, and a refusal.
  These are labelled examples; no backend ran.
- **Draft survival:** "Re-render panel now" replaces the panel's HTML the way an unrelated progress
  tick does in the app. Text being typed in a form comes back from the view state.

## Setup

The catalog must sit next to this README. Copy it from the frozen contract snapshot without
changing it (manifest SHA-256 `3703a92d800572e6430a6ed35d4a3082e99230eb63a971a74ceef57b81dc0caa`):

```sh
cp /private/tmp/chipwise-feature-review-contract-20261106/plate.feature-catalog.json apps/web/feature-review-demo/
```

Then serve `apps/web` with any static HTTP server and open `/feature-review-demo/`. The focused
test `apps/web/tests/feature-review-panel.test.mjs` also reads this copy, and skips its real-catalog
case while the copy is missing.
