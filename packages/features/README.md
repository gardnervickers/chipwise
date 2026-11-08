# Recognition evidence utilities

This package indexes the existing Specify recognition JSON. It does not run or
replace quiddity, edit project intent, generate operations, or establish that a
recognized feature is machinable.

`createFeatureCatalog({ analysis, mesh, extractionIdentity, reports })` preserves
the full source analysis and indexes explicit feature and face IDs in both
directions. Defining, constituent and other explicit face-reference roles stay
attached to their original record paths. Duplicate IDs are ambiguous; references
to absent faces remain unresolved. Source-existing annotations are separate
from manual project features and overrides.

`featureById`, `faceById`, `featuresForFaces` and `facesForFeatures` return read-only
views. `projectFeatureEvidence` overlays durable project entities using the
existing project value/geometry model. It does not create another reconciliation
policy: use `adoptDetectedPlan` from `packages/project/detector-adapter.js` inside
the existing project workflow.

`createSelection` captures an exact source hash, selected part, complete declared
binding metadata, loader version, recorded extractor identity, explicit IDs and
descriptors. Scoped lookup keys also include all of that binding metadata. `resolveSelection`
compares descriptor content canonically and never remaps an index after rows
move. Changed or ambiguous geometry requires an explicit decision. When an
extractor artifact identity is unavailable, the result says that its stability
is limited to the declared loader version; an ID without a stored descriptor
has only `same_source_id_only` assurance.

A resolved selection establishes source identity correspondence. It does not
establish complete topology, resolved dependent face references or independent
proof. Each selected item retains its unresolved referenced faces and evidence
status; a uniquely identified feature can still have incomplete source evidence.

Analytic surface descriptors are retained as extractor assertions. Triangulated
meshes remain approximations, with their own source binding and missing-face
metadata; triangle row positions do not create analytic face identities. Loops
and regions are selectable only when the input explicitly supplies IDs and
records. A feature profile is not silently promoted into a topological loop.

Accounting distinguishes faces with no supplied feature relation from explicit
unexplained, refused and unproved reports. An absent report stays unknown, and
recognition does not establish independent proof or machining availability.

The currently verified `IntentEngine` interface offers full snapshots of one
selected part. `planReextraction` retains a requested selection as intent but
explicitly plans a full selected-part extraction. It does not claim that a
subset was extracted or reconciled.

Focused checks:

```sh
nix develop -c node --test packages/features/test/*.test.js
```
