# Browser CAM foundation

Chipwise adapts the Rust and browser implementation of
[step2cam](https://github.com/pzfreo/step2cam/tree/79d4ef3d17b7d1652296bb963f500ddfda3ebcfe).
Exact source pins, licenses, and artifact checksums live in `upstream-sources.json`.
STEP recognition uses quiddity through specify-core; toolpath generation and
LinuxCNC posting use pinned stevecad/camlib with the retained wasm32 patch.

`rust/` contains the adapted planner/post, `crates/chipwise-feeds/` the pure Rust
feeds engine, and `crates/chipwise-project/` the project model. Browser state and
compute workers live in `packages/`; the active UI lives in `apps/web/`. `demo/`
and `references/step2cam/` preserve the imported reference. Upstream plan/G-code goldens
and geometry refusal cases remain under `tests/fixtures/`. Existing
`mymill_feeds` and Fusion adapters remain intact. Connecting Fusion to the Rust
engine is deferred; the active implementation work is the Rust/browser path.

Build with `nix develop -c scripts/build-web.sh`, then serve with
`nix develop -c python scripts/serve-web.py` at `http://127.0.0.1:8790`. The server
sends COOP/COEP headers. `--reference` builds the preserved upstream example;
`--ui-only` previews fixture UI without compute artifacts. That preview does not
establish STEP recognition or toolpath generation.

The dependency fetcher uses `robo-gh` and refuses to replace an unexpected or
locally edited vendor tree. It never reads credential files.

The build copies and fingerprints an immutable kernel source snapshot before
compilation, so independent edits can continue. `site/build-info.json` identifies
that snapshot with `kernel_source_sha256`; record that value with runtime
evidence. A later checkout change requires a new build to validate that change.
Builds retain complete UI and browser-module source/test cohorts separately.
Reusing a kernel preserves that binary's dependency provenance, rather than
substituting the current checkout's newer dependency manifest.

The prepared opt-in `--specify-from <artifact-directory>` route accepts the
separate source-built extractor's `artifact-manifest.json`, verifies every
declared file and pairs it with the chosen CAM build. `--kernel-from` can retain
the accepted CAM binary while that explicit extractor override records its own
source/toolchain provenance. Every real build emits
`specify/artifact-identity.js` from the actual packaged JS/WASM hashes for the
trusted static worker boundary. Manifest copying and recorded identity do not
enroll a pair for generic import: native/unit/face qualification and the literal
admission registry remain separate gates. The default downloadable extractor
and all already held sites remain unchanged.

`--output .cache/browser-builds/<name>` keeps an independent artifact stable
while another one is tested. `--kernel-from <existing-build>` verifies and reuses
its actual WASM/bindings, preserving the compiled kernel identity while hashing
the new UI and browser modules. The earlier UI reference remains at
`http://127.0.0.1:8792`. The isolated MAX first workspace prototype is served at
`http://127.0.0.1:8802`; compute proofs use their own pages and ports.

## Implementation and acceptance status

The active implementation is Rust/browser. Native and actual WASM feeds results
match the frozen Python oracle for all 311 cases and 9 invalid-input probes on
kernel `23ca735eed1de8fb69b9983f46554fcdf8c91b7c73633497fb4682969891bc2d`.
The same retained source compiled both native and WASM runners; fixture,
generator, source, and artifact hashes stayed fixed throughout that check.

The default sample still takes its cutting data from the explicit tool-library
snapshots. The validated Rust feeds engine is not yet active in that default
sample's planning flow. An opt-in profile-backed sample has its own nine-case
native/WASM proof; its presence must not be presented as machine-aware calculations
being active in every operation.

The actual browser project flow has also passed STEP detection, canonical
project adoption, an explicit facing-tool correction, real regeneration,
export, save/reopen, undo, and cancellation on that kernel. Its generated
LinuxCNC program remained byte-identical after reopening (181,597 bytes), with
5,001 motions clear against the declared fixture scene and no uncertain
motions. The earlier visible UI also passed real action and ZIP-button checks,
but its layout was rejected. It is preserved as an engine/interface reference.
The new Opus-designed workspace and corrected native roughing milestone is now
accepted on port 8805: source `1adc616d`, actual native stock/pose, checked ZIP
export, bounded trusted browser actions and the frozen R2 active Rust/browser
suite all passed. The original workspace prototype on 8802 and corrected
recorded preview on 8803 retain their earlier `23ca` kernel. The separately
held live 8804 candidate retains `267`; later work does not change those sites.
Feature-correction forms remain a separate next slice. This milestone makes no
legacy Python/Fusion or physical machining acceptance claim.

### Current UX candidate

The user explicitly requested a fresh **Opus 5.5 MAX** redesign with a central
operation scrubber and approved its direction ("Good direction"). Preserve that
visual direction during live binding. The sole redesign author is session
`f21e7f95-dc8e-44c7-811f-989ddc963b7f` in
`/Users/gardnervickers/.codex/worktrees/opus-max-cam-redesign/chipwise`.
The approved direction originated at MAX effort; the continuing author and all
current integration/review agents now run at HIGH effort under the user's cap.
The central scrubber must keep the selected operation, playhead, tool pose and
workspace views on the same cursor; stock replay will use the native retained
archive when live binding is enabled.

- **8802, held first preview:** 17 frozen source files and their manifest live
  under `/private/tmp/chipwise-max-first-preview-20261106/source`; the exact
  served output is the sibling `site` directory. The redesign supervisor owns
  its static server (exec session 88165). This is recorded data packaged with
  core `23ca`, not live `267` stock replay. UI digest starts `0648f512`, compute
  cohort `8cdf5114`, and build-info digest `b6b7092c`. Full identities are in
  [the immutable manifest](/private/tmp/chipwise-max-first-preview-20261106/manifest.json)
  and [independent readback](/private/tmp/chipwise-max-first-preview-identity-readback.json).
  [The first 1440 px screenshot](/private/tmp/chipwise-max-first-landing-1440.png)
  records that candidate.
- **Current corrections:** trusted-input QA found drag/release, Play-latch,
  1280 px layout and shared-cursor/selection linkage issues in 8802. The same
  MAX session delivered a corrected source freeze on 8803. Artifact replacement
  during a drag must also cancel both the drag and its resume-play latch.
  Source fixes or synthetic events do not by
  themselves establish trusted pointer/playback acceptance.
- **8803, live corrected recorded candidate:** 25 frozen source files and the
  unchanged built output live under
  `/private/tmp/chipwise-max-corrected-preview-20261106/{source,site}`. Integration
  owns its server (exec session 54705); compute owns the trusted-input QA hold.
  Its UI digest starts `edf3133d`, browser package cohort `95429d6b`, core
  `23ca`, and build-info digest `0325dc4e`. Live `267` stock is not activated.
  The supervisor's frozen checks passed 21 UI cases plus one actual-WASM case
  and syntax checks for 21 modules. Bounded trusted browser QA passed native
  cross-band/reverse drag, pointer release/natural lost capture, post-drag
  Play/Pause, operation/tool/inspector linkage and the 1280 px layout. The same
  connected slider survived all drags and resize. Native pointer-cancel without
  release and artifact replacement during a held drag were not exercised;
  source/targeted-test closure is separate from those missing native gestures.
  The [factual action packet](/private/tmp/chipwise-max-corrected-actions.txt)
  and [event/readback evidence](/private/tmp/chipwise-max-corrected-actions-evidence.json)
  record the exact scope. This remains recorded data, not fresh live generation.
  See the [source manifest](/private/tmp/chipwise-max-corrected-preview-20261106/manifest.json)
  and [source/HTTP identity readback](/private/tmp/chipwise-max-corrected-preview-identity-readback.json).
  The complete package source/test cohort is retained in the redesign worktree's
  `.cache/backend-context/package-cohorts/`. Keep both 8802 and 8803 unchanged
  during review; publish replacements only on explicit owner handoff.

- **8804, frozen real candidate:** 32 source files and the exact served site
  live under `/private/tmp/chipwise-high-live-preview-20261106/{source,site}`.
  Integration owns its server (exec session 2380). UI digest starts `e9e7a0a3`,
  build-info digest `4005da81`, core remains `267cfc35`, and WASM is `1571b2be`.
  It packages compute `ebca1e58` (complete source/test snapshot `ac0240b3`),
  corrected timeline `63cfad55`, project `17788dbc` and features `b0d6c5dc`.
  The same HIGH author connected real generation, native stock/assembly/pose,
  the central cursor, diagnostic events and checked ZIP export. Supervisor
  checks passed 30 cases across seven focused files with zero skips, syntax
  checks for 28 modules, and the final independent source closure. Bounded
  trusted browser QA passed actual generation, shared cursor/stock/pose,
  1280 px controls, visibility authority, checked ZIP bytes, held-source
  retirement and one/zero-frame refusal diagnostics, with no actionable UI
  defect observed. Native pointer-cancel and a newly accepted replacement
  artifact arriving during a held gesture remain unexercised. The ZIP Blob and
  its CRC/NC/report identities were checked; the OS download destination was
  not inspected. See the [factual action packet](/private/tmp/chipwise-high-live-browser-actions.txt),
  [resumed event/readback evidence](/private/tmp/chipwise-high-live-browser-resumed.json)
  and [ZIP proof](/private/tmp/chipwise-high-live-zip-proof.json).
  Preview streaming presentation
  is deferred (`preview:false`, 32 MiB native archive). Feature forms were not
  part of this binding slice. See the [source manifest](/private/tmp/chipwise-high-live-preview-20261106/manifest.json),
  [source/package/HTTP identity readback](/private/tmp/chipwise-high-live-preview-identity-readback.json)
  and [focused-check log](/private/tmp/chipwise-high-live-supervisor-focused-tests.txt).
  The complete package source/test cohorts remain in the redesign worktree's
  `.cache/browser-source-snapshots/`; the activation receipt and recipe remain
  under `.cache/backend-context/next-live-267/activation-identity.json` and
  `.cache/backend-context/NEXT-LIVE-BINDING.md`. Keep 8802, 8803 and 8804 stable.

- **8805, corrected-kernel candidate:** 36 frozen UI source/test files and the
  exact served site live under
  `/private/tmp/chipwise-high-stock-domain-preview-20261106/{source,site}`.
  Integration owns its server (exec session 65602). It pairs source `1adc616d`,
  WASM `e9893db3` and build `cbbdc991` with UI source `7bd63653` and the same
  browser package cohort as 8804;
  all 17 production UI files are byte-identical to 8804. The added test-only
  oracles distinguish the automatic-em12 296-motion case from explicit-em6
  facing's 327-motion case. Supervisor checks passed 32 cases with zero skips
  across eight files and syntax checks for 30 modules. Bounded corrected-kernel
  browser followup passed actual 296-motion generation, native stock/pose and
  operation boundaries, forward/reverse scrub and the exact checked ZIP.
  See the [factual browser packet](/private/tmp/chipwise-high-stock-domain-browser-actions.txt),
  [browser evidence](/private/tmp/chipwise-high-stock-domain-browser-evidence.json)
  and [ZIP proof](/private/tmp/chipwise-high-stock-domain-zip-proof.json).
  The first active-suite run passed 121 Rust and 225 Node tests with zero skips,
  then refused stale project-contract lock metadata. The original oracle fixture
  remains byte-identical; a reviewed exact consumer-lock qualification preserves
  its authorship and requires the same ten JS/Rust cases and unchanged project
  dependency closure. Focused qualification checks passed. The independent
  reviewer's complete R2 wrapper then passed with exit zero: 121 Rust tests,
  225 Node tests and all ten cross-language project cases, with zero skips or
  ignores. All source and artifact hashes remained unchanged. The R2 cohort has
  422 project source files, 356 verified vendor files and the same 89 runtime
  artifacts. Node test-file concurrency is one; each test retains its internal
  worker/race concurrency. Python/Fusion legacy acceptance is outside this slice.
  See the [UI freeze manifest](/private/tmp/chipwise-high-stock-domain-preview-20261106/manifest.json),
  [source/package/HTTP identity readback](/private/tmp/chipwise-high-stock-domain-preview-identity-readback.json),
  [final R2 source/vendor/HTTP seal](/private/tmp/chipwise-high-stock-domain-r2-final-identity-readback.json),
  [R2 review cohort](/private/tmp/chipwise-final-review-1adc-r2-20261106/cohort-manifest.json)
  [independent full-suite result](/private/tmp/chipwise-final-review-1adc-r2-result.json),
  [full-suite log](/private/tmp/chipwise-final-review-1adc-r2-suite.log)
  and [focused-check log](/private/tmp/chipwise-high-stock-domain-supervisor-focused-tests.txt).
  Keep this accepted candidate unchanged; the original failed cohort and the
  exact lock-qualification provenance remain retained separately.

### Non-UI continuation and UI handoff (2026-11-07)

Backend work has resumed while Claude owns the separate UI redesign. Backend
agents do not edit UI worktrees, `apps/`, component CSS or browser workspace
gestures. Accepted 8805 and all held previews remain unchanged. This tracker
remains the shared status record; changes below describe unpublished inputs,
not activation or acceptance of a replacement UI.

The stable interfaces available to the UI author are the reviewed feature
catalog/correction/project APIs, the R2 local-import client
`createStepImportClient().inspect()/prepareProject()/cancel()/dispose()`, and
the opt-in saved-profile feeds adapter `createFeedsSampleProject()` /
`resolveFeedsSamplePlan()`. Import first extracts without running toolpaths;
multipart sources require an explicit part choice, preparation requires an
explicit immutable machine/tool library, and the host owns adoption into its
current project. The approved old import R2 is a structural/lifecycle baseline;
generic import stays unavailable until the unit-qualified replacement below is
built and reviewed. The existing feature-host contract and archive retirement
rules remain authoritative for native validation; no additional backend helper
is needed for that host binding.
Every generic uploaded STEP must use `createStepImportClient` with the new
qualified extractor pair and its native-report admission gate, including guarded
part discovery. The older `createComputeClient` byte-input API is retained for
its explicitly held fixture scope; it does not establish generic upload
admission. A correct fixed-mm fixture result does not qualify arbitrary input
units or bypass the import gate.

Current exclusive backend ownership is: native STEP qualification and its
separate source/build inputs; import admission in
`packages/browser-compute/{runtime,step-import,step-unit-policy,worker}.js` and
focused tests; opt-in feeds preparation in
`packages/project/feeds-sample.js` and its tests; and integration's
`scripts/build_web.py`, `upstream-sources.json` and this tracker after the native
freeze. New paths listed here are reserved work, not claims that their
implementation has landed. UI authors should consume reviewed freezes and
avoid copying or editing these moving backend files. The threaded owner is
preparing a separate combined runtime artifact after the frozen 8807
production-client proof passed; any discovered source defect requires a
coordinated handoff before touching the import owner's `runtime.js`.

The native/import owners have agreed the first bounded normalization report:
`snapshot.provenance.unit_normalization` identifies policy
`uniform-file-units-v1`, resolved status, exact source SHA and selected part,
mm output, positive finite factor to mm, explicit radian interpretation and
factor one, and all inspected global/representation context IDs. V1 chooses a
single qualified 3D global context for physical geometry and checks that its
factors equal those actually used by all native consumers. Explicit unprefixed
SI steradian is inert, and unit-free 2D parametric contexts are admitted only
through the verified PCURVE/definitional-representation path; other context
relationships refuse.
Missing, unsupported, mixed or ambiguous contexts refuse before extraction;
there is no JavaScript scaling pass. This restriction is an availability
tradeoff that bounds the initial native implementation. Accepted geometry's
physical lengths in mm are the correctness requirement.

The new native source/build is frozen and independently reviewed: 17 admitted
cases, 42 refusals and three original baselines passed, including separate
trimmed-curve/NURBS angular checks. The exact pair is WASM `30968f01` / bindings
`1864bc4a`, source cohort `4eebe3f6`. Its ten-snapshot raw face-layout/source-entity
proof passed; independent comparison preserved all 144 baseline faces'
oriented triangle geometry within 1e-7 mm while some triangle buffers reordered.
Both import and face-map registries explicitly enroll this pair; the old
face-map contract remains separate. Focused coherent import checks passed:
22 source cases, one actual-native test covering original fixtures, six unit /
translation equivalents, early discovery refusals and explicit multipart
selection; 13 face checks included all ten actual snapshots. See the
[native freeze](/private/tmp/chipwise-native-unit-qualification-20261107/manifest.json),
[unit policy](native-step-unit-qualification.md),
[raw face proof](/private/tmp/chipwise-specify-raw-face-proof-final-20261107.json)
and [independent oriented geometry comparison](/private/tmp/chipwise-review-native-mesh-compare.json).
Threaded stock/pose support remains opt-in; its
isolated actual production-client browser proof passed on the held R2 artifact,
with final identity/readback review recorded separately below. The feeds
engine and saved-profile pipeline already have separate native/WASM evidence;
the default sample still uses explicit library cutting data, and no new math
endpoint or default UI activation is implied. Workers run focused checks; the
designated reviewer runs the full active suite once on each coherent frozen
replacement candidate.

The independent reviewer ran the unit-qualified backend compatibility wrapper
once with provisional streaming: **121 Rust tests, 287 browser tests and all
ten cross-language project cases passed**, with zero failures or skips. The
sealed candidate contains 452 source files, 230 exact backend overlay files,
356 verified vendor files and 96 runtime artifacts; all remained unchanged
before and after the run. Its 36 UI source/test files come from immutable
accepted 8805/R2, not the user's ongoing Claude redesign. This establishes
backend compatibility against that retained UI baseline and actual artifact
endpoints; it does not accept a new live UI. All three artifact settings
(`CHIPWISE_SITE`, `CHIPWISE_IMPORT_ARTIFACT`, `CHIPWISE_FEATURE_ARTIFACT`) selected
the same new site. The held CAM binary remains `1adc` / `e9893db3` / `cbbdc991`;
the separate Specify pair is `30968f01` / `1864bc4a`. See the
[cohort and exact recipe](/private/tmp/chipwise-nonui-unit-qualified-20261107-r1/cohort-manifest.json),
[independent review receipt](/private/tmp/chipwise-nonui-full-review-20261107.json)
and [prepared site](/private/tmp/chipwise-nonui-unit-qualified-20261107-r1/source/.cache/browser-builds/unit-qualified/index.html).
This candidate is retained without UI activation, deployment, legacy
Python/Fusion or physical machining acceptance.

### Current continuation: GPU prototype and stable UI preview

The user authorized an isolated `wgpu` tri-dexel prototype with real native and
browser execution, a separate CubeCL evaluation, and continued integration of
the Claude-authored UI. Production CAM stock, target verification and setup
transfer are not being replaced by this prototype.

The prototype lives in the independent `prototype/gpu-dexel` Cargo workspace;
production `Cargo.toml` and `Cargo.lock` remain unchanged. Native owns
`core/src` and the shared WGSL; the browser owner owns `web-crate/src` and the
neutral `web` harness; the oracle owner owns `oracle` fixtures and its independent
f64 comparator. Integration owns the prototype manifests/lock, immutable build
recipe and project Nix additions. CubeCL lives in its own
`prototype/cubecl-eval` workspace and lock. Current CubeCL requires Rust 1.95;
the additive `nix develop .#cubecl` shell pins its upstream manifest without
changing the default Rust 1.91.1 or the system toolchain.

This is a sampled-ray 3D model: three orthogonal ray families retain multiple
occupied intervals in a fixed material frame while continuous sphere-tool
capsules remove material. The proof includes multiple cuts, a rotated-setup
case, whole-batch refusal on capacity overflow and current-request publication
gates. Endpoint tolerance is an engineering fixture criterion; center-ray
agreement does not establish whole-cell occupancy bounds or production
remaining-material/gouge certification. Native Metal and browser WebGPU must
both execute the same WGSL and return readback checked against the independent
oracle. Compilation alone is not acceptance. Resource refusal and cancellation
must not publish partial or retired material as current. Both actual GPU paths
now passed the 14 expected fixture outcomes on the same final WGSL `05749397`:
native Apple M4 Max Metal and browser WebGPU on a non-fallback Apple Metal
adapter. The native oracle checked 88,747 sampled occupancy points; maximum
fixture endpoint error was approximately 0.00004671 mm, below the declared
0.001 mm fixture threshold. Capacity and declared near-parallel numerical
refusals remained refusals. Actual controlled device destruction returned an
error without publishing stock; browser cancellation, stale completion and
failure gates finished with zero owned workers. See the
[native source/binary/proof freeze](/private/tmp/chipwise-gpu-dexel-native-20261107/frozen/manifest.json),
[final browser GPU proof](/private/tmp/chipwise-gpu-dexel-final-r2-20261107/browser-proof.json)
and [source/artifact/HTTP seal](/private/tmp/chipwise-gpu-dexel-final-r2-20261107/browser-proof-seal.json).
The immutable browser build has source cohort `47be8ee2` and build-info
`04de068e`; its 19 source, 13 artifact and 14 HTTP readbacks matched. The
independent frozen review passed the full active wrapper once: **121 Rust,
290 browser and ten cross-language project cases**, plus all **30 prototype
oracle/transport checks**, with zero failures or skips. All 477 source, 356
vendor, 105 retained production and 14 GPU artifact files stayed unchanged.
See the [frozen prototype cohort and recipes](/private/tmp/chipwise-gpu-prototype-review-20261107-r1/cohort-manifest.json)
and [independent acceptance receipt](/private/tmp/chipwise-gpu-prototype-review-20261107-r1/independent-review.json).
CubeCL's moving evaluation source was explicitly excluded from this accepted
target. These functional proofs make no speedup or machining-validation claim.

The separate CubeCL 0.11.3 evaluation also completed actual native Metal and
browser WebGPU execution: all 14 expected outcomes passed in each environment
(ten complete, three capacity refusals and one declared numerical refusal),
with 88,747 sampled occupancy witnesses per environment. Three generated WGSL
variants were captured; they are distinct from the main handwritten shared
WGSL. The observed maximum fixture endpoint difference was approximately
0.0000306 mm, with the same limited fixture interpretation. Its independent
[41-file technical freeze](/private/tmp/chipwise-cubecl-evaluation-20261107-r1/manifest.json)
and [evaluation/recommendation](/Users/gardnervickers/src/github.com/gardnervickers/chipwise/prototype/cubecl-eval/EVALUATION.md)
retain the separate source, toolchain, generated shaders and actual receipts.
CubeCL is a viable authoring alternative; the direct wgpu/WGSL implementation
remains the reference for this phase. CPU initialization, per-batch readback,
payload and lifecycle differences prevent a speed or accuracy ranking from
these runs. Reproduction details are in its
[README](/Users/gardnervickers/src/github.com/gardnervickers/chipwise/prototype/cubecl-eval/README.md).

The [wgpu README and runnable commands](/Users/gardnervickers/src/github.com/gardnervickers/chipwise/prototype/gpu-dexel/README.md)
cover native execution and the neutral [8812 GPU harness](http://127.0.0.1:8812/web/index.html).
This completed prototype/evaluation stage changes no production toolpath,
stock-transfer, CAD-target or fixturing model. All changes remain uncommitted;
no commit, push, deployment or physical machine action was performed.

The stable product preview is [localhost:8806](http://127.0.0.1:8806), independent
of accepted 8805 and the neutral GPU proof page. Its detached server reads the
atomic `/private/tmp/chipwise-live-preview-20261107/current` checkpoint pointer.
The owning UI coordinator retains the
[server configuration](/Users/gardnervickers/.codex/worktrees/opus-max-cam-redesign/chipwise/.cache/live-preview-runtime/config.json)
and [readback](/Users/gardnervickers/.codex/worktrees/opus-max-cam-redesign/chipwise/.cache/live-preview-runtime/readback.json)
with its restart/log context. It currently serves an accepted checkpoint;
unreviewed UI changes are not automatically published.

At an explicit idle boundary, integration activated 96 exact accepted combined
R2 backend/package/build/fixture files into the UI author's worktree, preserving
all 55 authored application files and retaining the previous backend. The
[activation receipt and exact build recipe](/Users/gardnervickers/.codex/worktrees/opus-max-cam-redesign/chipwise/.cache/backend-context/accepted-r2-activation-20261107/identity.json)
bind that handoff. The separate author resume is awaiting interactive Claude
authentication after an OAuth 401; no credential was retrieved or replaced.

### Next candidate: feature correction

The next host candidate is reserved for port 8806; it is not yet built or
served. Accepted 8805 and its R2 source/runtime cohort stay unchanged. The
feature-correction component's initial 13-file freeze passed 39 focused checks;
its remount/focus correction and independent review's 14-finding batch were
frozen as R2 with 48 focused checks passing. Subsequent source/browser review
closed those 14 findings but found two residuals: an obsolete historical
receipt's Undo claim and loss of a partial rectangle on a second Escape. The
same component author froze those corrections as R3 with 53 focused checks
passing. Independent Opus HIGH review is GO with no medium-or-higher finding;
all 12 narrow browser cases passed with exact HTTP identity for all 13 files.
R3 was activated at an explicit f21-idle boundary: its complete 11-file delta
changed no other authored host file. The same f21/HIGH author is resuming
combined follow-through; host/native acceptance remains pending. R2 remains
held and unactivated. The initial freeze remains unaccepted;
its retained
[manifest](/private/tmp/feature-corrections-high-freeze/manifest.json) and
[focused log](/private/tmp/feature-corrections-high-freeze/focused-tests.log)
are component evidence, not host/native acceptance. Host source writing is now
authorized in parallel: the same f21/HIGH author may edit unpublished
app/session/views/tests against the immutable component's
[stable pull API](/private/tmp/chipwise-feature-corrections-stable-pull-api.md),
including the three separately queued clarity cues. This does not authorize
copying moving component files or accepting the combined candidate. Activation
of the corrected component required review/browser closure and an explicit
f21-idle handoff; combined review and the final full suite still follow.
Before host writing began, integration provisioned the exact immutable 13-file
baseline as an unpublished input, preserving all 36 prior host files. The
[baseline receipt](/Users/gardnervickers/.codex/worktrees/opus-max-cam-redesign/chipwise/.cache/backend-context/feature-host-old-component-baseline/identity.json)
records that copy and the separate 43-file test context. No moving component or
STEP-import code was copied.
The standalone demo's 43-file dependency context is independently retained in
[its snapshot manifest](/private/tmp/feature-corrections-context-freeze/snapshot-manifest.json).
Its old-context/native-unavailable tests remain distinct from the production
host's current project/compute cohorts.
The [pull-API clarification](/private/tmp/chipwise-feature-corrections-stable-pull-api-clarification.md)
explicitly preserves the reviewed host archive-retirement lifecycle; candidate
preflight never becomes accepted-project simulation or export authority.
The [R2 manifest](/private/tmp/feature-corrections-high-freeze-r2/manifest.json)
and [complete delta](/private/tmp/feature-corrections-high-freeze-r2/delta-from-old.json)
retain all 13 component files: 11 changed, including two production files and
nine demo/test/documentation files. Its 43-file context remains unchanged. None
of this R2 delta is copied while f21 is writing. The
[R3 manifest](/private/tmp/feature-corrections-high-freeze-r3/manifest.json) and
[R3 delta from the original baseline](/private/tmp/feature-corrections-high-freeze-r3/delta-from-old.json)
superseded it directly, without intermediate R2 activation. The
[R3 activation receipt](/Users/gardnervickers/.codex/worktrees/opus-max-cam-redesign/chipwise/.cache/backend-context/feature-component-r3-activation/identity.json)
records all 13 verified component files, the 11 changed paths, 42 unchanged host
files and 43 unchanged isolated-context dependencies. The matching test/demo
cohort and stable project/compute/features backends were retained.
The [R3 browser packet](/private/tmp/feature-corrections-r3-browser-actions.txt)
and [browser evidence](/private/tmp/feature-corrections-r3-browser-evidence.json)
establish standalone component behavior, not the unfinished host/native binding.

The [host/native contract](/private/tmp/chipwise-feature-correction-host-contract-high.md)
uses the existing feature catalog, correction helper, project adapter and native
worker. No new backend helper is required. Candidate validation covers the
selected operation's actual ordered setup prefix; it cannot replace accepted
project output or authorize export. The host owns validation cancellation,
currentness and retirement of native stock while preserving bound diagnostic
metadata. These lifecycle gates require focused host checks after binding.

A reviewed reentrant-commit correction in the existing project helper is now
activated only in the idle managed worktree: `feature-edits.js` is `8ad9a808`,
project runtime cohort `b6e739f4`, and complete source/test cohort `e59117c5`.
Exactly the helper and its focused test changed; the former project cohort is
retained. Independent 19-case checks and actual `1adc` native cases passed.
The managed compute/features cohorts and accepted 8805/R2 stay unchanged. See
the [activation receipt](/Users/gardnervickers/.codex/worktrees/opus-max-cam-redesign/chipwise/.cache/backend-context/project-reentrant-activation/identity.json)
and [native proof](/private/tmp/chipwise-feature-edits-reentrant-1adc-native-proof.json).
Separately, a future MAIN-only project-helper extension is adding descriptors
for native-supported facing/roughing/pocket stepdown and stepover, plus contour
stepdown, while preserving that reentrant fix. Its review and activation belong
to a later idle handoff. The current f21 host remains on project `b6e739f4`/
`e59117c5`; this future helper is not copied under its active writer.
The current MAIN extension's fresh audit found no reproducible defect: 23
focused helper checks and eight actual-WASM checks passed against held
`1adc`/8805, without source edits. Supported pass fields changed actual native
values and NC; reset after reopen restored baseline NC, and contour's unsupported
stale pocket stepover remained unresolved until reset. The
[native pass-parameter proof](/private/tmp/chipwise-feature-pass-parameters-native-proof-20261107.json)
is backend evidence, separate from UI activation and the later combined suite.

In parallel, the STEP-import backend owner is adding `step-import.js`, an
additive runtime parts action and focused tests in the main checkout. This work
does not change Rust. Its four-file R1 freeze passed 49 focused checks and a
separate actual Specify/held-`1adc` Node-worker probe. Independent source review
then found a Buffer ownership/copy defect; the owner prepared a minimal R2
copy correction and regression proof. R2 is now independently approved: 51
worker-focused checks, one actual-WASM check and 14 independent focused cases
passed for structural identity/lifecycle behavior on the qualified inputs.
Further actual unit probes found a genuine generic-import gap in pinned Specify:
a valid DERIVED_UNIT centimetre probe returned 2.54 mm instead of 25.4 mm, and missing
context fell back without qualification. Native implementation of the bounded
uniform-file policy above is now frozen and independently qualified on a
distinct source-built pair. Its explicit registry enrollment does not activate
a UI or replace the default downloadable extractor. The coherent backend
compatibility candidate has passed its independent full suite; generic import/UI
activation remains separate, while fixed-mm 8805 is unaffected.
Compute runtime cohort is `b0762c85`, complete source/test cohort
`10b581a4`. Neither import cohort is activated. See the retained
[R1 manifest](/private/tmp/chipwise-step-import-review-20261106-r1/manifest.json)
and [approved R2 manifest](/private/tmp/chipwise-step-import-review-20261106-r2/manifest.json).
The managed f21 worktree's compute cohort remains stable
until a reviewed import handoff and explicit idle activation; integration does
not copy or build another backend under an active author. The final coherent
8806 candidate will receive its own focused browser evidence and one full active
Rust/browser suite by the designated reviewer.
Future unified recipes set both `CHIPWISE_IMPORT_ARTIFACT` and
`CHIPWISE_FEATURE_ARTIFACT` to the exact candidate. The import variable is
harmless before that test cohort is included; missing artifacts fail rather
than skip once it is included.
Feature-host work currently retains compute `ebca1e58`/`ac0240b3`, so the approved
MAIN import change and its eventual UI/browser import binding remain separate.
A separate HIGH supervisor is commissioning an isolated Opus HIGH
`step-import-panel.js`/CSS/demo/test component for that later phase, using the
approved R2 import API and 8805 visual style. Its own worktree and eventual
port 8766 demo do not touch the active host, feature component, backend or
existing browser session. No panel or import backend activation occurs under
the active f21 feature-host writer.
The same backend owner separately froze a pure `mesh-face-map.js` and
focused/native proof in MAIN's features package, under the reviewed current-mesh
and known-Specify contract. R1 is independently approved: 23 worker-focused
cases, 11 independent cases and one actual-Specify check covering five snapshots
passed. See the
[face-map manifest](/private/tmp/chipwise-face-map-review-20261106-r1/manifest.json).
It does not change the features index, runtime or approved import R2. Its
eventual activation also waits for a later explicit idle
handoff; the active feature host keeps features `b0d6c5dc`/`1dd9c90a`. Its native
proof reuses `CHIPWISE_IMPORT_ARTIFACT`, without a third artifact setting.
Future picking must supply the currently displayed immutable mesh on every
lookup and preserve native triangle order; a stale callback or a mutated mesh
object does not satisfy that caller contract.
Separately, the current `runThreadedJob` one-shot API refuses retained simulation
and closes its owned worker group at completion. The opt-in production
`createThreadedComputeClient` controller is already present in MAIN's
`threaded-job.js`, with the reviewed R2 threaded runtime/worker/broker and focused
tests; the unit-qualified wrapper above covers that same source. It is not
enabled by the UI. Port 8807 serves
an isolated neutral proof artifact. The native dual build was performed separately
from the future JS controller cohort, using only accepted immutable corrected
`1adc` Rust/vendor and `ac0240b3` baseline packages. The native build is complete:
nightly single WASM `ce77c31d`/build `b6f01cec`, shared WASM `b7098f88`/build
`4b2a9b96`, with both streaming and shared thread features as applicable. See
the [dual native identity](/private/tmp/chipwise-thread-native-dual-build-identity-1adc.json).
Its new nightly single variant also passed the
[311-case native/WASM feeds differential and nine invalid-input probes](/private/tmp/chipwise-thread-dual-nightly-single-feeds-proof-1adc.json).
The separate production JS R1 cohort passed 54 focused checks, but source review
found reentrant fallback-preview retirement. Corrected R2 (`d8ba8ba4`/`2fdd73a4`)
passed 56 worker-focused and 57 independent checks; source review is GO. The
actual production-client browser proof passed at
`http://127.0.0.1:8807/proof/index.html`, using the reviewed `6f338b11` module
and production `createThreadedComputeClient` API. Ten real jobs reached two
active Rayon workers (indices 0 and 1); 52 provisional chunks arrived, with the
first 950.12 ms before the native return. Plain/shared results matched exact
701-motion NC and native stock. Retained pose/probes/binding, edit/seek abort,
first-chunk cancellation and child-allocation fallback passed; all logical
worker/archive/preview budgets ended at zero. This functional result is neither
a speedup claim nor an observation of physical thread exit. See the
[browser evidence](/private/tmp/chipwise-thread-production-browser-proof-20261107-r2.json),
[final source/artifact/HTTP seal](/private/tmp/chipwise-thread-production-browser-proof-20261107-r2-seal.json),
the
[frozen proof artifact](/private/tmp/chipwise-thread-production-proof-20261106-r2/manifest.json)
and [critical HTTP/native identity readback](/private/tmp/chipwise-thread-production-proof-r2-identity-readback.json).
This publishes no UI/default enablement or full-suite acceptance. Existing
8801/8805 evidence stays separate; no speedup or
observed physical thread-exit claim follows from the planned work.
The final seal verified 99 source, 97 artifact and 15 critical HTTP files with
no mismatches and the required isolation headers. No source changed during the
proof. A later changed runtime or unit-qualified extractor requires its own
combined receipt; this proof remains bound to the held R2 cohort. An injected
real WASM trap and the precise native execution phase at cancellation remain
outside the observed scope.
The unit-qualified site's ordinary stable CAM artifact differs from the
nightly plain/shared pair proven at 8807. The separately accepted combined
candidate pairs those two unchanged nightly `1adc` peers with the reviewed
unit-qualified JavaScript, Specify pair and explicit import/face admission.
No controller merge or rewrite was needed. Its neutral 8810 browser proof passed
actual trusted-worker import and preparation, native source/part normalization
reports, source-face selection, translated-cm normalization and missing-unit /
foreign-part refusal before exercising the production threaded client. Ten
jobs reached two Rayon workers; 52 chunks included delivery before native
return. Exact 701-motion NC and stock matched the plain peer; retained
forward/reverse/partial stock and pose, edit/seek cancellation, first-chunk
cancellation and allocation-error fallback passed, ending with all logical
worker/archive/preview quotas at zero. See the
[combined browser receipt](/private/tmp/chipwise-nonui-thread-unit-combined-20261107-r1/browser-proof.json)
and [104-file HTTP/source/artifact seal](/private/tmp/chipwise-nonui-thread-unit-combined-20261107-r1/browser-proof-seal.json).

The first combined full-suite candidate passed 121 Rust tests and 284 of 287
browser tests, then stopped on three strict oracle identity gates for the new
nightly plain peer. Independent execution subsequently matched both unchanged
historical workloads: exact automatic-em12 296-motion NC and explicit-em6
327-motion NC, plus the latter's six retained-replay geometry/role/stock checks.
The [separate exact-peer qualification](/private/tmp/chipwise-plain-nightly-oracle-qualification-20261107/manifest.json)
preserves the original table, canonical receipt and their authorship. Extra
296 stock/role observations are not promoted to independent historical oracles.

R2 adds only a pinned backend qualification record, its exact four-field
identity selector, negative checks and one isolated accepted-baseline test
helper adapter. Unknown or partially matching identities still refuse, and
the original expected NC/geometry/stock assertions remain unchanged. All
production application/backend/native artifacts match the browser-proven R1;
only validation assets and their build metadata differ. The reviewer ran the
fresh R2 wrapper once: **121 Rust tests, 290 browser tests and all ten
cross-language project cases passed**, with zero failures or skips. Its sealed
457 source, 356 vendor and 105 artifact files remained unchanged. See the
[final combined cohort and recipe](/private/tmp/chipwise-nonui-thread-unit-combined-20261107-r2/cohort-manifest.json)
and [independent R2 review receipt](/private/tmp/chipwise-thread-unit-r2-full-review-20261107.json).
Accepted unit R1, the first combined candidate, held 8807 and accepted 8805
remain unchanged. No live UI/default activation follows from this acceptance.

For the separate Claude UI handoff, consume the final frozen package/artifact
cohort rather than copying moving MAIN files. Generic local STEP flows use
`createStepImportClient` and its owned extraction handle, explicit library,
part choice and native admission report; the host adopts only a current ready
candidate. Face picking uses the exact qualified pair and the current immutable
displayed mesh, preserving triangle order. Opt-in threading uses
`createThreadedComputeClient` from `threaded-job.js` with the paired nightly
plain/shared manifest, retaining the reviewed cancellation/retirement rules.
The bounded feeds UI can use the existing saved-profile adapter and
[exact feeds handoff](/private/tmp/chipwise-feeds-backend-handoff-20261107.md).
Actual UI adoption/cancellation/export gestures, default enablement and any
later changed runtime need their own coherent handoff and acceptance. General
mixed-unit support, independent target-relative remaining-material checks,
continuous setup stock transfer, physical thread-exit observation, real-WASM
trap injection, speedup measurements, Fusion/controller deployment and physical
machining remain outside these proofs.

The [feeds UI contract](/private/tmp/chipwise-feeds-ui-contract-high.md) is ready
for a later slice. It reuses existing Rust math and saved-profile generation;
no new math endpoint is needed for that proposed first phase. It is not active
in the current feature/import candidate. A fresh non-UI inspection found no
backend implementation gap for that bounded opt-in facing/drilling phase, and
all four focused adapter tests passed. The
[current backend handoff](/private/tmp/chipwise-feeds-backend-handoff-20261107.md)
records exact inputs/outputs, saved-profile provenance, currentness and native
refusals for the UI author. Existing maths/native/WASM proofs were not rerun.

The **live** binding uses the corrected native-pose timeline helper
`63cfad55`, rather than `9094e3ee` in the recorded `95429d6b` cohort. Its unchanged
strict differential passed five cases and 64 native queries with zero position
or known-time error on the final `267` binary; missing rapid speed keeps the
known start time zero while interior time remains unknown. See the
[independent pose differential](/private/tmp/chipwise-immediate-pose-native-267-final.json)
and [ready next-cohort identity](/private/tmp/chipwise-next-livebinding-package-ready-identity.json).
This working-tree activation does not update any held site or the recorded
candidate's frozen package tree. At a fraction-zero boundary the immediate
timeline pose belongs to the last completed motion; `incomingOperationId`
identifies the next operation. A positive fraction sweeps the next motion.
Do not invent motion across physical tool-change gaps.

The old 379-file review cohort and the earlier 40-file UI are rejected-layout
references. No full suite was run on that rejected UX. The coherent 8805/R2 suite
is recorded above. If real Features uses `feature-edits`, set
`CHIPWISE_FEATURE_ARTIFACT` to that exact artifact so both actual-WASM feature
cases run without an opt-in skip; byte-identity guards must match its packaged
model/adapter. If live Simulation uses `provisional-streaming`, run
`scripts/check.sh --streaming` to enable only `step2cam/provisional-streaming` in
the native suite. Do not use a default-feature test run
as evidence for cfg-gated simulation code.

The one-file browser export was independently downloaded and opened as a ZIP;
entry names, CRCs, exact NC bytes, report identity, and final saved project
revision were checked. The accepted NC also converts into 5,044 display segments
from 5,001 posted motions, retaining five explicit gaps rather than inventing
travel across unknown transitions; arc display error is bounded below 0.05 mm.
The retained [actual download proof](/private/tmp/chipwise-browser-download-proof-success.json)
is engine/interface evidence from the earlier UI cohort, not certification of
the new MAX controls.

The separate real-worker check established overlapping synchronous WASM calls
for independent setup snapshots, identical output at worker budgets one and two,
and termination/replacement on cancellation. It does not establish shared-memory
threading within one operation. A separate optional shared-memory artifact has
now passed its own real-browser proof: ten independent roughing depth-preflight
jobs reached two active Rayon workers with distinct indices, and the 14,752-motion
NC matched the plain peer for the same input. Global admission stayed within
four usable contexts. Normal completion, cancellation and injected allocation
failure requested termination of the main-owned caller/children and retired
their admission before fresh baseline fallback. This is logical retirement
under the browser worker API, not observed physical thread exit. Stock commits
remain ordered. This experimental runtime is not activated in the UI, and the
functional proof does not establish a performance speedup. The exact execution
phase at cancellation and an injected actual WASM trap remain unproved; the
accepted evidence covers the recorded ownership, output, admission and fallback
cases.
The isolated 8801 artifact remains unchanged for review. See the
[actual inner-thread proof](/private/tmp/chipwise-owned-inner-thread-browser-proof.json),
[external final readback](/private/tmp/chipwise-owned-inner-thread-after-readback.json)
and [independent acceptance](/private/tmp/chipwise-owned-inner-thread-independent-review.json).

The isolated optional streaming kernel
`267cfc35b8fb404d9cad5b0ec786dd3b00b98fb8f23714568517caaec24dd99e`
has passed actual browser provisional-chunk delivery before the synchronous WASM
call returned, retained-stock forward/reverse/partial queries, tool/holder poses,
stock and fixture witnesses, stale-query rejection, quota/cap refusal, and
cleanup to zero retained bytes and workers. It replays the same nominal planning
motion stream used for posting, not independently imported arbitrary NC.
Unconfigured target-gouging/remaining-material checks remain unknown. This is a
separate capability; the accepted `23ca` kernel lacks these simulation exports.
The full 5,001-motion canonical job fits within the 32 MiB task payload cap,
with five checkpoints and no truncation. Independent Node checks exercised
65 seeks and 17 committed-motion endpoints across all five operations while
preserving the ordinary task/finish result and exact NC bytes.
Retained evidence includes the
[browser streaming/stock proof](/private/tmp/chipwise-final-browser-stream-stock-proof.json),
[independent review](/private/tmp/chipwise-stream-stock-independent-review.json),
[eight-case final-WASM endpoint proof](/private/tmp/chipwise-final-wasm-simulation-proof-267cfc35.json),
[full-job browser archive](/private/tmp/chipwise-full-archive-browser-proof.json)
and [six-case full-job Node replay](/private/tmp/chipwise-full-job-replay-node-267cfc35.json).

A separate held-`267` failed-generation proof passed with a controlled nominal
holder/fixture obstruction. Native replay retained the stock before the rejected
trial at completed cursor 1, fraction zero; rejected motion 2 remained diagnostic
event geometry only, and partial seeks into that trial were refused. The refused
result contained no posted program and remained ineligible for export. This
Node endpoint/binding check does not establish visible UI event selection. See
the [actual-WASM proof](/private/tmp/chipwise-native-failed-generation-event-proof-267cfc35.json)
and [independent focused rerun](/private/tmp/chipwise-native-failed-generation-independent-review.json).
`scripts/check-wasm-failed-generation.mjs` adds validation only and does not
change the retained kernel or require a new source cohort.

The separate native roughing stock-domain correction is approved at patch
`e1b32e6a`; its exact patch hash is declared in `upstream-sources.json`.
Strict normal rematerialization reproduced all 356 handed-off vendor files.
Its new immutable source is `1adc616d`, with WASM `e9893db3` and build identity
`cbbdc991`. Focused actual-WASM checks passed the eight simulation endpoint
cases, all 311 frozen feeds cases plus nine invalid inputs against the same
native source, and nine saved-profile/native-to-NC cases. See the
[simulation proof](/private/tmp/chipwise-stock-domain-wasm-simulation-proof-1adc616d.json),
[feeds differential](/private/tmp/chipwise-stock-domain-wasm-feeds-proof-1adc616d.json)
and [saved-profile proof](/private/tmp/chipwise-stock-domain-wasm-feeds-pipeline-proof-1adc616d.json).
The separate [full-job replay proof](/private/tmp/chipwise-stock-domain-full-job-replay-1adc616d.json)
passed all six cases against the independently fixed 327-motion native contract,
including exact NC, normalized source geometry/roles and final stock aggregates.
Its complete archive used 8.52 MB of the 32 MiB cap. The
[immediate-pose differential](/private/tmp/chipwise-stock-domain-immediate-pose-1adc616d.json)
passed five cases and 64 native queries with zero setup/model position or known
nominal-time error. Contract selection pins source, WASM, bindings and build
identity; unknown identities fail. The historical `267`/5,001-motion contract
remains separately fixed in `tests/fixtures/browser-cam/retained-replay-contracts.json`.
These are Node endpoint proofs, separate from the 8804 UI. The
corrected MAX workload has 296 motions; the explicit em6-facing replay workload
has 327. Their existing material/fixture checks and independent stock-cell
comparisons have distinct scope. The explicit development `StockFront` mode
keeps its previous guide semantics and is excluded from the new material-domain
guarantee. See [the native change report](native-roughing-stock-domain.md).
The combined 8805 UI/kernel cohort has its own accepted frozen full suite and
browser evidence above; no new kernel has been activated on 8804.

The same optional `267cfc35` binary passed nine native/WASM profile-to-NC cases
using immutable saved profiles: machine limits, overrides/reset, missing-input
refusal, and exact save/reopen and cross-target NC bytes. Its opt-in fixture
enables facing and three drilling operations (179 motions); roughing is disabled
with a persisted reason, and automatic bore-entry loads remain outside that
model. The default sample's static cutting-data distinction above still applies.
The [nine-case profile-to-NC proof](/private/tmp/chipwise-wasm-feeds-pipeline-proof.json)
records the exact enhanced source snapshot, validation inputs, compiled binary
and native comparison. The separate
[311-case feeds differential](/private/tmp/chipwise-final-core-feeds-review-23ca735e.json)
remains bound to the accepted `23ca` binary.

Manual/corrected through-hole geometry requires an explicit numeric exit
clearance. The native guards and actual browser check pass: unknown clearance is
refused without a program, while the declared 9 mm sample clearance produces 19
motions clear against its three nominal fixture bodies. Visible UI action checks
remain a separate acceptance gate. The accepted active-suite run belongs to the
frozen 8805/R2 cohort above; it was not run on the rejected layout.
PathPilot/controller
acceptance, physical cutting, continuous stock transfer between setups, and
wiring the existing Fusion extension to Rust remain deferred.

## Shared vise example

`tests/fixtures/browser-cam/vise-plate.json` is the single source for sample
dimensions, transforms, and fixture-check cases. The build publishes it as
`samples/vise-plate.json`. It uses the frozen 100 x 60 x 10 mm plate inside
104 x 64 x 11 mm stock. In the top setup frame, stock spans `[0,0,-11]` to
`[104,64,0]`; the model origin for that setup is `[-52,-32,6]`.

The two 120 x 12 x 16 mm jaw boxes center at `[52,-6,-12]` and `[52,70,-12]`,
so their tops are at Z-4. The 150 x 110 x 30 mm body centers at `[52,32,-35]`,
with its top at Z-20. The scene and UI derive these solids from the shared
`setup.fixtures` array. Nominal fixture clearance is 2 mm. The separate high-jaw
project regression remains an unsafe placement; lowering the illustrative
sample's jaws does not turn that earlier collision into a clear result.

The sample includes an inset descent and a deliberately invalid feed inside the
fixed jaw. The actual checker must establish their results. Sample geometry,
nominal tool assemblies, source/post checks, and a rendered scene do not
establish a physically safe vise setup. Jaw-held edges can constrain reachable
material; generated coverage must retain that distinction.

## Verification boundaries

Operations within a setup share sequential stock state. Independent setups
start from their declared bounding boxes. The initial implementation does not
verify continuous stock transfer between setups; output retains each setup's
work origin and preparation assumptions. This boundary is separate from modal
post checks, mesh/stock simulation, and physical setup acceptance.

Python/Fusion tests, Rust planner/feed/project tests, browser module tests, and a
browser smoke check provide separate evidence. The reviewer runs the full suite
on a frozen candidate; workers run focused checks. Source tests do not establish
live Fusion Apply/Cancel behavior or physical machining safety.

Machine configuration, calibrations, and live tool catalogs remain in the
external checkout selected with `FUSION_CAM_CONFIG_ROOT`; this browser work does
not modify LinuxCNC runtime files.

## Browser compute regression checks

After a stable full build, run:

```sh
nix develop -c node scripts/verify-wasm-bridge.mjs
```

This loads the actual generated WebAssembly in Node, sends the frozen plate
through `create_job`, `run_task`, and `finish_job` with JavaScript JSON
round-trips, and confirms that changed immutable payloads are rejected. The
numeric round-trip is significant: JavaScript writes `1.0` as `1`, while Rust
may distinguish their JSON storage forms. The engine fingerprints their finite
numeric values and continues to validate complete task/result contents.

The isolated optional simulation endpoints can be checked against their exact
retained source with:

```sh
nix develop -c node scripts/check-wasm-simulation.mjs --artifact-root .cache/browser-builds/streaming-final-candidate
nix develop -c node scripts/check-wasm-full-job-replay.mjs --artifact-root .cache/browser-builds/streaming-final-candidate
```

The profile-to-NC proof also compares native execution from that same immutable
kernel. Its additional native runner and validation inputs have separate hashes:

```sh
nix develop -c node scripts/check-wasm-feeds-pipeline.mjs --artifact-root .cache/browser-builds/streaming-final-candidate --source-root .cache/kernel-snapshots/267cfc35b8fb404d9cad5b0ec786dd3b00b98fb8f23714568517caaec24dd99e-0f7a1382fec7cf6b --validation-root .cache/validation-snapshots/feeds-pipeline-8da6eff17a89f773b0c65f3ad13f0194c383b616b45bd0f3bd6b76e6615a3683
```

For the separate real browser proof, serve the full build, open the local page,
and run this in browser developer tools:

```js
await (await import('./compute/browser-proof.js')).runComputeProof()
```

The returned evidence compares generated artifacts at worker budgets one and
two, measures overlapping synchronous WASM calls in distinct dedicated workers,
checks cancellation and replacement, and checks authoritative STEP bytes remain
intact. It uses explicit independent setup candidates of the same declared
incoming stock. It does not infer continuous stock transfer or split dependent
operations within one setup. Its timing is integration evidence, not a sampled
performance benchmark. Record the built kernel digest with the result and keep
these checks separate from visual UI QA and physical machine validation.

## Published UI integration (2026-11-07)

The author-published five-stage UI is a separate lineage under `stepcam/`, based
on `cefff16`: `107bd53`, `eaf405e`, `b147b16`, `04fe7aa`, and `dccc4f0`.
The exact `dccc4f0` source builds and runs at `http://127.0.0.1:8816/` from
`/private/tmp/chipwise-published-ui-dccc4f0-20261107/source`. Its tracked source
is unchanged. The build manifest, focused-test log, stage screenshots, and
browser fault-injection evidence are under that snapshot's parent directory.
Seven focused native override tests passed; the designated reviewer owns the
full-suite run on the combined frozen candidate.

The real browser opened the plate as 100 x 60 x 10 mm with eight holes, one
setup, and 553 nonempty NC lines. This candidate is blocked for publication:
a matching current-request worker error leaves the prior NC program exportable
in Post. The direct Specify release pair also lacks the accepted source-bound
unit qualification, and the source can remove refused operations before posting
remaining operations. It contains neither the accepted GPU prototype nor the
Rust cutting-data bridge. Material selection records the choice with the job;
it does not change cutting data yet.

The next observed author revision is exact
`8b517f052b5b1188afd4f25f822bb5493ed3486c`, adding finished-part gouge and rapid
checks in the simulation. Separate app-managed backend and Claude UI worktrees
start at that revision. The backend owner handles worker/unit guards, rejected
operation outcomes, and native/build changes. The Claude owner handles app-only
export/current-request and persistence behavior. Integration copies only their
frozen owned-file manifests into a new exact-base candidate, checks it at port
8818, and submits that complete frozen result for independent review.

Port 8806 still points to the previously accepted local artifact at
`/private/tmp/chipwise-high-stock-domain-preview-20261106/site`. The existing
`.cache/live-preview-runtime/config.json` records the current observed,
candidate, and published identities and validation state. During this active
chat, check the remote author/main heads at bounded build and review milestones;
record an advanced revision before publication. After reviewer GO, atomically
switch the existing preview pointer and verify HTTP artifacts and the rendered
app. No host schedule or service is created for this integration loop.

The frozen backend overlay has now been copied by its 29-file hash manifest
into `/private/tmp/chipwise-published-ui-combined-8b517f0-20261107-r1/source`.
Its separate backend prebuild passes seven focused actual-WASM cases on the
newly built binary, including whole-program refusal after a later-setup error.
The independently qualified Specify pair is exact. The rebuilt CAM binary has
a different byte hash from the worker's build, so its own focused proof is
retained rather than claiming binary equivalence.

The reviewer ran the full native suite once: 28 passed and 13 failed. All 12
new override/gate tests passed. The 13 failures were classified against focused
upstream evidence as 11 missing legacy fixture cases, one preexisting slot-depth
expectation, and one preexisting bore refusal that now blocks the complete
requested program. The suite remains non-green; the reviewer found no remaining
backend blocker. Fourteen native input hashes match the combined source, so
this result carries without rerunning the full suite for an app-only overlay.
The final UI freeze and actual combined-browser currentness/export checks remain
pending. Python/Fusion suites are outside this active acceptance scope.

The first combined candidate (R1, source cohort `7055e2d9`, port 8818) passes
actual-browser baseline generation, retained invalid-feed refusal, job reopen,
source-bound mm/cm/inch equivalence, missing/derived-unit refusal and valid-file
recovery, pending/error export denial, wrong-source rejection, and Undo recovery.
The pending-edit check held requests for feed 771 and then 772: the inspector
kept 772 after the older 771 response, saving stayed blocked, and the current
response posted actual NC with feed 772. Scope receipts are under
`/private/tmp/chipwise-published-ui-combined-8b517f0-20261107-r1/acceptance`.
Preliminary import receipts 03/04 are excluded because their harness checked
idle before asynchronous file reading had sent a request; corrected receipts
07/08/08b wait for the actual request and establish the stated outcomes.

R1 remains blocked by an actual source-file read ordering bug. `openFile`
awaited `File.arrayBuffer()` before reserving the selection's request identity
or invalidating old exports. Holding an older read left the old program
saveable; selecting a newer valid cube and then completing the older plate
read replaced the newer source with the older one. Receipts 05/06 preserve
this reproduction. A bounded Claude app/tests follow-up owns selection intent
before file/bootstrap/job reads, stale completion/error handling and current
read-error refusal. R1 source/artifacts stay unchanged; R2 starts from the same
published base and exact frozen backend, with a new UI freeze and fresh browser
acceptance before independent review. Port 8806 remains on the earlier accepted
artifact until that gate passes.

## Reviewed published UI on the stable preview (2026-11-07)

`http://127.0.0.1:8806/` now serves the reviewed R2 five-stage page. The base is
`8b517f052b5b1188afd4f25f822bb5493ed3486c` plus exact uncommitted backend29/UI7
owner overlays; it is not the untouched upstream commit. The combined source
cohort is `5439e7213f29b668f492233b6d27458ea75a1ea1d78caa908b043760604e7fc0`,
and the app hash is
`6bb3d666d4969ae93e2abecaec2b5a7b202c44df3e06224bf2b65c864f550c31`.
The output manifest hash is
`19d8470c39a2327ad29f8f70187b37fd6e797febe8c188cfdaca2e5985ac39d1`.
The source and artifact live under
`/private/tmp/chipwise-published-ui-combined-8b517f0-20261107-r2`.

Independent Claude rendered review found no publication blockers. Its post-review
seal confirmed 274 source files, 20 assets, the output manifest and 27 evidence
files unchanged. The current app passed 33 focused DOM tests and all nine actual
browser acceptance groups, including source/job read ordering, stale errors,
bootstrap replacement, pending authored values, export denial, retained refusal,
settings/NC persistence and source-bound unit rejection/recovery. The same seven
tested native-WASM runtime hashes and fourteen native review inputs carry into
R2. The full native suite remains 28 passed and 13 classified legacy failures;
all 12 new override/gate tests passed. Python and Fusion suites were excluded
from this active acceptance scope. No native full-suite rerun was made for the
app-only change.

Immediately before publication, Robo-Gardner readback confirmed both remote
main and the author branch still at the stated base. The existing preview
pointer was atomically switched, and all 22 HTTP reads (20 assets, the manifest
and the root entry) matched the reviewed hashes with the isolation headers.
The detached server PID stayed 14730; no host service or schedule was added,
and no existing user browser tab or storage was changed. Reload the stable
preview to load the new page. Exact publication and rollback records are
`publication-readback.json` and `rollback-record.json` in the R2 directory.
The prior accepted rollback target remains
`/private/tmp/chipwise-high-stock-domain-preview-20261106/site`.
The existing `.cache/live-preview-runtime/config.json` remains the current
observed/candidate/published version record.

The GPU engine remains a separate prototype. This page uses the bounded CPU
WebAssembly worker, illustrative tools/cutting data, bookkeeping-only material
selection, and sampled top/bottom simulation. Fixture, independent target,
controller and physical-machining validation are not established by this gate.

The next bounded UI iteration has two nonblocking review findings: explain
when the requested opposite-side roughing produces no actual opposite setup,
and tag unedited demo cutting data as placeholder/library rather than
"engine" while removing the duplicated placeholder warning. These findings do
not reopen the accepted correctness gate or authorize broader feature work.

## Tool/machine managers and Fusion Rust bridge (active 2026-11-07)

The new work starts from current remote `8b517f0` plus every reviewed R2
backend29/UI7 overlay, not from a bare upstream checkout. Five managed feature
worktrees isolate the pure model/native profile changes, tool UI component,
machine UI component, host UI integration, and Fusion/native helper changes.
Their exact paths and R2 foundation manifests are recorded in the existing
`.cache/live-preview-runtime/config.json` featureWork record and
`/private/tmp/chipwise-feature-foundation-20261107`. The stable 8806 preview
continues to serve the accepted R2 source while these changes are developed.

The tool and machine components have separate Claude owners and separate
component/CSS/test files. A later Claude host integration owns app/router wiring
after those components and the backend schema freeze. The pure backend owner
handles validation, persistent browser-profile formats, and actual worker/native
consumption. These controls must change the generated job and its enforced
limits; they do not imply machine calibration or physical setup acceptance.

The Fusion tree activates the existing `crates/chipwise-feeds` source and frozen
oracle fixtures. All 16 calculation/table files and the JSON dispatch example
match the accepted 311-case proof byte-for-byte. The native-helper owner adds
transport and source-binding only; the Fusion owner adapts the existing Python
preview/apply/cancel pipeline and packaging. A separate validator owns focused
parity/lifecycle tests. The integrator owns root Cargo/Nix/lock/build changes.
The minimal root workspace contains only the feeds crate, explicitly excludes
the standalone stepcam workspace, and preserves accepted dependency versions.
Locked offline Cargo metadata confirms the feeds and CAM workspaces remain
separate. No calculation rewrite, external configuration edit, controller
operation, source commit or push is part of this work.

Workers run focused checks. The reviewer runs each final active scope's full
suite once on frozen inputs; results carry into the final combined candidate
only when its exact source/dependency/runtime inputs match. No candidate may
replace 8806 until its source, actual browser/native behavior, and independent
review gates pass. Continue bounded read-only remote checks at work milestones,
and record an upstream advance before deciding how to reconcile it.

Fusion native activation is now verified on disk. Root's guarded activation
changed exactly the two primary calculator/recipe helpers and their two runtime
manifests, preserving the registered entrypoints, pinned Python, external
config_root values and the recorded 67 core/Cargo/registration inputs. Both
configured primary helpers passed native protocol/source/binary probes and
actual pure fixture calculations against the retained 108-file package.
The native source identity is `8c35b820…726c5`, binary `1101f768…91fc8`.
Readback is in
`.cache/fusion-native/8c35b820b882b7cd41d2228d0d26c5c2b2ffb2f74d3d796066e747e5c1d726c5/activation-candidate/activation-readback.json`.

The sibling `chipwise-fusion-native-0.1.0` directory is now configured runtime
state despite living below `.cache`; retain it. Original bytes/modes are in
sibling `activation-backup`, with guarded rollback through
`activation-candidate/activation_guard.py rollback` using the pinned Python.
Rollback refuses unrelated or mixed later edits. The activated recipe helper
contains a separately reviewed runtime.repo handoff line; never overwrite it
with the older frozen source helper during a future primary handoff.

No Fusion reload/restart or document/Apply command was performed. Running
add-ins can still hold old in-memory helper modules until the user's manual
reload. On-disk activation and helper probes do not establish live Fusion
Apply/Cancel behavior or physical-machining acceptance. The tool/machine UI
pipeline continues independently; stable 8806 still serves accepted R2 until
its new combined candidate passes browser and independent review gates.

The current Fusion on-disk runtime now points to the separately reviewed
minimum-stepdown bundle under
`.cache/fusion-native/min-stepdown-e5a710ce0d2643c8/chipwise-fusion-native-0.1.0`.
Its activation changed only the two runtime pointers (both hash `5398c034…`),
verified 110 bundle files, preserved the old 108-file bundle and all recorded
partner-owned helper/UI files, and retained native source `8c35b820…` and binary
`1101f768…`. Actual configured palette and recipe probes passed; the palette
accepted a declared 3 mm minimum DOC and rejected crossed bounds. The adapter
uses the existing Rust Range capability, with no native rebuild or API change.

Current readback and rollback backups are in that new bundle parent's
`activation-candidate/activation-readback.json` and `activation-backup`.
Retain the new configured bundle and the prior 8c35 package needed by rollback.
No Fusion reload or CAM action was performed by this integration worker; the
partner coordinates idle reload. The managed HOST source still carries its
independently reviewed original native Fusion adapter cohort plus the pending
reviewed recipe-routing variant. It does not yet contain the partner's minDOC
adapter hunks. Keep those source cohorts distinct, and never overwrite primary
helpers, runtime manifests or partner-owned panel/dashboard/workspace files
from the managed HOST tree.

A separate reviewed primary palette-lifecycle fix now binds incoming messages
before docking and provides the guarded floating fallback. Its primary
`fusion_addins/MymillCuttingData/MymillCuttingData.py` hash is
`d0fb052875c93792be76c5800a15850c954a9b7af5b7628e3f97990810e9c1ea`;
the companion workspace-dashboard tests are separately owned by the partner.
Review receipt: `/private/tmp/chipwise-fusion-palette-lifecycle-final-review-20261107.json`
(993 passed, 5 expected failures on that exact cohort). This is an entrypoint
source overlay, outside the sealed 110-file minDOC bundle. Preserve both primary
files and include this reviewed fix during future source reconciliation. The
partner coordinates fresh palette recreation; this browser integration worker
has made no Fusion or CAM action.

The first tool/machine host freeze exposed a pending-read choice race: choosing
a job library and then explicitly choosing the default during a held STEP read
could be replaced by the older saved selection. Its narrow Claude app/test
repair is in progress; native, store and component inputs remain frozen.
The initial package attempt needed the same scoped managed-worktree permission
as native compilation and stopped before copying the host app. No incomplete
site was served or promoted. Use the corrected source freeze for final browser
acceptance and retain actual frozen source bytes as well as hashes before any
further repair.

Partner-observed Fusion live UI evidence: the Rust-backed minDOC bundle and
reviewed primary entrypoint displayed 2 setups / 11 operations Ready, with
Min stepdown visible in finishing-contour Limits. The CAM expression hash
was unchanged and no feeds or settings were applied. The validation script
used script-scoped adsk.autoTerminate(False); production source did not add
it, so ordinary add-in lifetime remains unproven. The partner removed its
temporary probe handlers and retained the sealed 110-file bundle unchanged.
This integration worker made no further Fusion actions.

The partner later updated the separately loaded primary dashboard for a stable
single-open toolpath accordion and scroll-anchor retention. Primary dashboard
SHA `e21047f509e8d6285283c22b6ca15a543f9ec2f6ddee133439f64f87ab6279a3`,
CuttingData README `b6a18feb5beaed63da6b85abceacb66750f4577c5f4b2ebfdee38182cf6ffcc4`,
and focused dashboard-details test `bbef0d5187d1787146c0b4391d8b30fdb880786e484643211813ed135a7b2d27`
were verified on disk. Partner evidence: 88 dashboard checks passed, actual
browser accordion/scroll checks passed; HTML-only reload retained one handler
and unchanged CAM expressions. Entrypoint, workspace state, native bundle and
runtime manifests were unchanged. This dashboard source cohort is separate
from the sealed native bundle and historical activation input hashes. Preserve
these primary files; do not overwrite them from HOST.

The retained 47aa feature snapshot built successfully through the normal Nix
packaging script, including all four manager assets. Its own WASM pair passed
13 actual native profile cases, and all 27 HTTP assets/entry/manifest checks
matched local hashes and isolation headers at candidate port 8826. Exact
17 native CAM and 203 reviewed Fusion variant input hashes carry unchanged.
Actual isolated-browser discovery proved the pending manager-context fix,
per-program same-T1 tool mapping, native machine cap refusal/recovery, real
clearance-to-NC changes, deleted-tool explicit recovery preserving authored
stepdown, stale/wrong-profile rejection, and profile file atomic rejection and
roundtrip. It found two further workflow blockers: automatic ref filtering on
library changes and partial setup inheritance rejected by strict snapshots.
These join draft loss in one bounded Claude repair. Publication remains
blocked; stable port 8806 is still accepted R2. Frozen evidence summary:
`/private/tmp/chipwise-tool-machine-candidate-20261107-r3/actual-discovery/discovery-summary.json`.

The final tool/machine feature snapshot is frozen at app `a61e721c3213e476ec6d91a051a20aa24e7d8ce730fd9aa9a7ed8ad45dbf0751`,
cohort `60bc49e6ae5eecb4e4d368982cf5636da70fc134cf75e3db6753bbaaee5286b0`.
All 697 retained source bytes match (340 foundation/owned plus 357 pinned
vendor files); all 27 HTTP checks pass. Independent full JavaScript: 178
passed, zero failed/skipped; focused UI: 161 passed. Twelve fresh actual
browser groups passed, including real stage/Back/Post/cross-manager draft
guards, ordinary library-switch refusal with targeted reference recovery,
preserved stepdown/feed overrides and unaffected setup refs, partial setup
projection without persisting inherited IDs, missing-ID refusal/recovery,
both held-source selection races, stale native answer export-hash stability,
reload persistence and truthful global-default following. Six final screenshots
and exact receipts are sealed in
`/private/tmp/chipwise-tool-machine-candidate-20261107-r4/acceptance/acceptance-manifest.json`.
The native 13-case proof, 17 CAM inputs, 203 Fusion variant inputs and historical
34-pass/13-failure native boundary carry unchanged. Stable 8806 remains prior
R2 until retained Claude UX closure; no Fusion runtime or user browser state
was changed by feature acceptance.

PUBLISHED tool/machine feature preview at 2026-11-07T19:04:54.960478+00:00 —
http://127.0.0.1:8806/ now atomically serves the reviewed final R4 artifact.
Base commit `8b517f052b5b1188afd4f25f822bb5493ed3486c` plus exact uncommitted
owner overlays; source cohort `60bc49e6ae5eecb4e4d368982cf5636da70fc134cf75e3db6753bbaaee5286b0`,
app `a61e721c3213e476ec6d91a051a20aa24e7d8ce730fd9aa9a7ed8ad45dbf0751`,
native CAM WASM `561830b718b8e0492d8de03b75fcc5770e00be5145d812ecb7b5e77b61fbabd3`.
The final fresh ROBO check found main and Claude UI branch still at the base;
these local feature overlays have not been committed or pushed upstream.
Full JavaScript 178/178, focused UI 161/161, 12 fresh actual browser groups,
13 carried exact-pair native WASM cases, and all 27 post-switch HTTP
asset/entry/manifest hash and COOP/COEP/CORP/no-store checks passed. Native
full source review remains 34 passed / 13 classified historical failures; it
was not rerun for unchanged native inputs. The retained Opus 5.5 HIGH UX
review closed F1/F2/F3 and setup inheritance with no blocking finding.
The copy flag in receipt02 was measured after manager closure; receipt03 and
the open-manager screenshot confirm correct copy. Sealed receipts are intact.
Keep the nonblocking generic Clear setup choice action for later refinement:
it clears the whole override row, while Machines Same as job preserves the
work offset and is tested.

Publication readback: `/private/tmp/chipwise-tool-machine-candidate-20261107-r4/publication-readback.json`.
Rollback record: `/private/tmp/chipwise-tool-machine-candidate-20261107-r4/rollback-record.json`;
retained prior target `/private/tmp/chipwise-published-ui-combined-8b517f0-20261107-r2/source/stepcam/site`.
Final UX report: `/private/tmp/chipwise-tool-machine-final-ux-review-20261107/followup/review.md`
SHA `20238d0724cd0e04642f925ff3e19db5b21535ccc683732de8f4aa84054b0c2f`.
No server restart, forced user-tab reload, source commit/push, Fusion runtime
change or external machine/controller configuration change occurred. Browser
cutting data remains typed/static; Fusion Rust/minDOC activation and later
primary dashboard/entrypoint overlays remain separately recorded. GPU is
still a standalone prototype.

Fusion status update — explicit per-operation plunge override bundle installed
and independently verified on disk, separately from published browser R4/a61e.
Active bundle: `.cache/fusion-native/plunge-override-c2cc9bcb55c22610/chipwise-fusion-native-0.1.0`;
both runtime manifests SHA `92045575a1e8a14cfc444a08edbf3e87f09c54add3d4fcddc9609969ebe80000`.
Native source `8c35b820…` and binary `1101f768…` are unchanged. The optional
`plunge_feed_mm_min` override applies to modeled milling presets after the
automatic solver, requires finite positive values at or below the machine cap,
and explicitly reports `entry_load_validated=false`. Current Auto and recipe
results remain exactly unchanged. Root-reported review: 1006 Python passed /
5 expected failures, 91 dashboard checks, 21 focused native checks.
Activation readback: `/Users/gardnervickers/src/github.com/gardnervickers/chipwise/.cache/fusion-native/plunge-override-c2cc9bcb55c22610/activation-candidate/activation-readback.json`.
Independent installed readback PASS: `/private/tmp/chipwise-plunge-independent-installed-readback-20261107.json`.
This establishes installed files/protocol/calculation behavior, not live plunge
UI acceptance. The peer now holds live refresh while defining the user-requested
cleared-entry assumption for contour and analogous finishing Auto. All further
runtime changes are held; that requested Auto policy is not installed.

Preserve the peer-owned primary panel, dashboard, workspace state, README and
tests pinned by `/Users/gardnervickers/src/github.com/gardnervickers/chipwise/.cache/fusion-native/plunge-override-c2cc9bcb55c22610/activation-candidate/freeze.json`.
Primary panel and bundled native adapter have different hashes/imports; do not
copy the whole primary panel into HOST. Retain the prior minDOC bundle and
activation backups for rollback. The published browser artifact, its runtime
WASM, stable pointer and user browser state are unchanged. This update writes
only this tracker and live-preview status metadata; no source, Fusion, runtime,
controller, commit or push action was performed.

Fusion status update — accepted `finishing-positioning-v1` caller policy is
now installed, independently of published browser R4/a61e. Both runtime
manifests SHA `dc1ae549217c2755313f251c4f0941964df8d0a67550b554b89d7764661b8c6e`
point to `.cache/fusion-native/finishing-positioning-34d6254f69246f1c/chipwise-fusion-native-0.1.0`.
Native source `8c35b820…` and binary `1101f768…` remain unchanged. Eligible
default/finish contours and typed baseline milling finishers assume cleared
entry: Auto follows the final machine-bounded applied cutting feed, and an
explicit plunge override wins. Ramp true excludes, false allows, and unknown
is eligible only with absent/noRamp data. Rough/HSM, bore, drill, thread, face,
adaptive, synchronized and CSS operations remain excluded. Calculation
result/ramp/lead and recipe behavior are unchanged; metadata names
`finishing_positioning`, retains the heuristic and reports
`entry_load_validated=false`.

Root-reported review: 1040 Python passed / 5 expected failures, exact peer
JavaScript 95 passed, focused native 68 passed. Actual primary readback passed
policy, cap, minDOC and unchanged recipe checks. Activation readback:
`/Users/gardnervickers/src/github.com/gardnervickers/chipwise/.cache/fusion-native/finishing-positioning-34d6254f69246f1c/activation-candidate/activation-readback.json`.
Independent installed readback for this new bundle is pending Astra; prior
explicit-only readback does not qualify it. Peer API-only live refresh is
pending. Visual acceptance is unavailable while the Mac is locked; no live
policy UI acceptance or CAM Apply is claimed. Root will provide the peer
outcome separately.

Latest eight peer-owned primary source/test hashes were verified read-only
against `/Users/gardnervickers/src/github.com/gardnervickers/chipwise/.cache/fusion-native/finishing-positioning-34d6254f69246f1c/activation-candidate/activation-plan.json`.
Preserve all peer panel/UI/state/README/test paths and the actual primary
recipe-routing helper. Retain the prior explicit-only plunge bundle, earlier
minDOC bundle and activation backups for rollback. Browser artifact/pointer
a61e and all frozen source/site bytes remain unchanged. This status update
writes only the existing tracker and live-preview metadata, with no runtime,
Fusion/controller, network, commit or push action.

Final Fusion finishing-policy status — independent installed readback PASS:
`/private/tmp/chipwise-finishing-independent-installed-readback-20261107.json`.
Peer API-only HTML refresh and transient result-cache clear also succeeded:
`/private/tmp/chipwise-finishing-live-readback.json`.
One HTML handler remains, and all 11 operations are freshly ready/ok from the
finishing-positioning runtime. Four contours and Chamfer1 report
`finishing_positioning` / `entry_load_validated=false`; their applied-preset
plunge equals the final cutting feed. Contour5 (2): 280.56864026486267 mm/min
versus retained heuristic 37.409152035315024; Chamfer1: approximately
268.9453125 versus 89.6484375 mm/min. Adaptive, bore, face and drilling
strategies have no new finishing policy. Eligibility is strategy/caller based,
not inferred from a display name such as Precision Bore Contour.
The CAM parameter fingerprint was exactly unchanged before/after, preserving
user edits; no CAM Apply occurred.

This is live Fusion API evidence, not live visual inspection: the Mac remains
locked and live visual acceptance is unavailable. Peer browser presentation
and unit-conversion checks were separate evidence and must remain distinct.
Current runtime SHA `dc1ae549…` / native source `8c35b820…` / binary
`1101f768…` and published browser a61e remain unchanged. The peer task is
complete. This final update changed only tracker/status metadata, with no
source/site, runtime, Fusion/controller, network, commit or push action.

Read-only depth/ramp investigation is pending after operator feedback seeking
faster ramps and deeper cuts. Core-objective escalation is deliberately paused:
the declared incoming allowance for finish-only contours may be wrong when WOC
defaults to D; the user reports 0.1–0.25 mm incoming allowance. Frozen fixture
comparison `/private/tmp/chipwise-finish-allowance-fixture-probes.json`
(SHA `d3ecc2306864e8e01e4dfd837d6168e3e0c4ce7178bc07e4786bbde49151e68d`)
shows WOC=D=6.35 mm giving DOC 4.4376 mm, versus fixed WOC 0.25 mm reaching
the 15.2 mm DOC cap under the same constraints/minDOC. These are illustrative
fixture results, not actual-cut recommendations. Research:
`/private/tmp/chipwise-depth-ramp-policy-report.md` and
`/private/tmp/chipwise-adaptive-write-contract-audit-20261107.md`
(latest audit SHA `43224eb549d51461d58f811554440a5b9c7f66b1439474abbccf16c08cb87351`).

The adaptive writer conflates modeled peak maximumLoad with nominal
optimalLoad. Evaluated controls confirm peak = optimalLoad + loadDeviation;
observed growth is consistent with that relationship, not a controlled
experiment. The minimum proposed next contract is depth-only: preserve radial
expressions, model the current peak, and check maximumLoad readback using the
existing rollback. Variable WOC is deferred. New defaults must preserve
explicit and legacy overrides; incoming stock must not be inferred from
outgoing stockToLeave. Operator 150% ramp feedback is evidence only: no 1.5
reference factor has been implemented or evaluated here, and circular
correction is not applied twice.

The peer owns primary adapter/UI work and will provide an exact staged
contract. Runtime and CAM edits remain held; no implementation is authorized
by this research note. Accepted finishing-positioning API evidence and the
published browser R4/a61e remain as recorded above. This update changes only
this tracker; no code, runtime, site, Fusion/controller, network, commit or
push action was performed.

Manual browser operation-strategy choice is now active user scope, including
plate roughing currently fixed to raster. Existing managed HOST is an exact
697-file match for published R4/a61e; existing backend tree matches all 17
reviewed native inputs. Reuse those isolated trees and preserve the accepted
source archive. The backend owner will expose only actually supported native
patterns and explicit override/capability semantics; the Claude UI author will
own the operation-inspector dropdown and focused UI tests. This is manual
selection, not an automatic strategy heuristic rewrite. Existing profile,
draft, reference, inheritance and stale-export protections are required.
Current preview 8806 stays on reviewed R4 until combined native/UI/browser
checks and independent review pass. Foundation audit:
`/private/tmp/chipwise-manual-strategy-20261107/foundation-audit.json`.
Separate Fusion peer source/runtime policy work is untouched. No sample
asset swap, source commit or push is part of this step.

Strategy contract v1 is frozen: roughing-only `strategy` choices are
`automatic`, `raster`, and `offset`; Automatic keeps the existing economical
Raster. Offset uses actual camlib Offset guides. Adaptive is deliberately
unexposed because its engagement/orbit/boundary inputs are not represented.
Unsupported choices or incompatible operation kinds refuse the full program
without fallback. Native `strategyCapabilities`, requested `strategy` and
prepared/generated `effective_strategy` will distinguish choices from emitted
results. Automatic reset deletes only that override. Contract:
`/private/tmp/chipwise-toolpath-strategy-ui-20261107/STRATEGY_CONTRACT-frozen.md`.
Acceptance includes actual motion-coordinate differences, saved-job/Undo/reset
behavior and held-response/export currentness; current R4 plate roughing is
258 motions with coordinate hash `421c38e70c178c317d8fb34ee9dbcde49a228798f69075ed277366c3857fe2a4`.

Fusion side-task update, separate from current browser strategy work: peer
API activation rebound the exact `ff7f8d36…` operation contract and aliases,
restored two handlers, released hold/busy, refreshed HTML, and observed 11/11
fresh ready operations. Runtime SHA `20ea8f0894dcda3b500e4d35768c794210cacc56be17a39b19ca392cedf82fe0`
now selects `.cache/fusion-native/depth-ramp-63a625132fe8c2a0/chipwise-fusion-native-0.1.0`;
native source 8c / binary 1101 remain unchanged. Four contours target and select
DOC 26 mm: explicit WOC 0.0635 is preserved; the other three assume 0.25 mm.
Current Adaptive Top peak 3.8974342 mm selects DOC 5.709790548 mm for a 13 mm
target, not the earlier source-only 11.619 probe. Nominal radial expressions
and derived peak match the actual operation. New valid references produce
ramp feeds 334.95753691 and 248.656078125 mm/min.

Live API receipt: `/private/tmp/chipwise-depth-ramp-live-readback.json`.
Independent four-case installed-policy receipt:
`/private/tmp/chipwise-peer-installed-readback.json`
SHA `fdae8557f08575f4c207e41da3ec6b87e375a1508ceb181863a25374165cbe4c`.
CAM fingerprint is unchanged; no Apply occurred. Review boundary remains
honestly non-green: full Python 1057 passed / 7 unresolved startup failures /
5 expected failures; peer JS 103 and focused native 74 passed. Maintenance is
complete; rollback requires a fresh action-specific peer hold/ACK, not reuse
of an old ACK. Preserve the previous bundle and all primary peer inputs pinned
by `/Users/gardnervickers/src/github.com/gardnervickers/chipwise/.cache/fusion-native/depth-ramp-63a625132fe8c2a0/activation-candidate/activation-plan.json`.
Browser R4/a61e remains published while manual browser strategy work proceeds
independently. This status update made no source, runtime, Fusion/controller,
site, network, commit or push changes.

Manual strategy final candidate is frozen at app
`29da3801a007e6622d8101ace9bf4fe5a3fd941857d38c01200963ceb356e95d`,
702-file source cohort `8f9aa3cc3629d29dd6b69c5b4b660f9f71e93c65a3b6489a31f150bfc80f2427`,
with native WASM `02a49605d52259de913a9e26ae7d44a9ec4d28386c6076c2e6754115bf73ba8e`.
Independent full JS: 188 passed / zero skipped; full native: 38 passed /
13 unchanged historical failures, including four new strategy tests passed.
The exact rebuilt pair passed 13 strategy and 13 profile WASM cases. Eight
actual browser groups / 11 successful action receipts cover actual Raster
equivalence and Offset motion differences, strategy-only reset preserving
feed/DOC, Undo/Redo/save/reopen/reload, pending/stale response export guards,
literal invalid string/non-string refusals and supported-strategy numeric
refusal/recovery. All 27 HTTP/source/artifact checks pass. Sealed evidence:
`/private/tmp/chipwise-manual-strategy-candidate-20261107-r2/acceptance/acceptance-manifest.json`.
Initial no-change-import, capitalization and local numeric-validation harness
attempts are excluded and explicitly distinguished from successful native
refusal evidence. Core Claude UX was acceptable; bounded same-session
supplemental closure remains pending. Stable 8806 still serves accepted
R4/a61e, whose rollback path/hash/headers were rechecked. No Fusion, primary
peer source, example-asset swap, controller, commit or push action occurred.

PUBLISHED manual roughing strategy control at 2026-11-07T23:06:46.731677+00:00 —
http://127.0.0.1:8806/ now serves app
`29da3801a007e6622d8101ace9bf4fe5a3fd941857d38c01200963ceb356e95d`,
source cohort `8f9aa3cc3629d29dd6b69c5b4b660f9f71e93c65a3b6489a31f150bfc80f2427`,
base `8b517f052b5b1188afd4f25f822bb5493ed3486c` plus exact uncommitted
reviewed R4 and backend6/UI2 overlays. Native WASM:
`02a49605d52259de913a9e26ae7d44a9ec4d28386c6076c2e6754115bf73ba8e`.
Reload the page, select Roughing, then choose Toolpath strategy: Automatic,
Raster or Offset clearing. Automatic retains the prior economical Raster.
Offset changes actual clearing coordinates; on the plate the default roughing
path has 51 motions versus Raster 258, with facing unchanged. This is not a
physical machining or fixture qualification claim.

All gates passed: independent JS 188/188; native 38 passed with 13 unchanged
historical failures (all 4 new strategy tests passed); exact-pair WASM 13
strategy plus 13 profile cases; eight actual browser groups / 11 successful
action receipts; all 27 post-switch HTTP asset/entry/manifest hash and
COOP/COEP/CORP/no-store readbacks. Final retained Opus 5.5 HIGH UX closure
was acceptable without blockers:
`/private/tmp/chipwise-manual-strategy-ux-review-20261107/followup/review.md`
SHA `2c8d4190b2aefe67a7c7f4842061049fc1d74d33c4bb99d708763a7e72670979`,
carrying the original core UX report 6d893e27 and source/native reviews.
Wrong-kind recovery was not separately browser-exercised; root accepted the
source/shared-handler/current UI-unit/native evidence as a nonblocking
validation boundary. No extra code or tests were added after the final seal.
Fresh prepublication ROBO checks still found both remote branches at 8b517;
these local feature overlays remain uncommitted/unpushed.

Readback: `/private/tmp/chipwise-manual-strategy-candidate-20261107-r2/publication-readback.json`.
Rollback: `/private/tmp/chipwise-manual-strategy-candidate-20261107-r2/rollback-record.json`;
prior accepted R4/a61e site retained at
`/private/tmp/chipwise-tool-machine-candidate-20261107-r4/site`.
No server restart, forced user-tab reload, browser-profile reset, primary/Fusion
source/runtime/controller change, example-asset swap, commit or push occurred.
GPU remains standalone and the demo remains plate.step.

Fusion cap status update — stepdown-cap bundle installed separately from
published browser 29da. Both runtime manifests SHA
`1a538e7f5a3d3a779ef8ca63780cd88f2caee30b36d5fa2f442fbfb9f90ff6c5`
select `.cache/fusion-native/stepdown-cap-9f4ec919da7952c7/chipwise-fusion-native-0.1.0`;
manifest `704afce5…`, adapter cohort `a81ea3f0…`. Only panel/README bundle
source changes; Rust source 8c / binary 1101, UI, ff7 contract and recipe are
unchanged. Maximum DOC is capped by valid flute/stickout before existing
operation envelopes, preserving requested intent and refusing hard-minimum
conflicts. The diagnostic reports a geometry/profile ceiling, not the final
tightened operation bound (for example facing). Legacy positive coercion is
unchanged; valid numeric UI inputs are assumed.

Review boundary: full R2 Python run had 1071 passed / 4 stale-fixture failures /
5 expected failures. Final corrections were three test-fixture-only changes,
with all four affected focused checks passing; no full-green rerun is claimed.
Focused native checks: 32 passed. Fresh peer hold plus second-check ACK was
consumed once (reported ACK 0824 / normalized 2717c). Installed core guard
and readback passed in approximately 0.31 seconds: both runtime configs/probes,
actual primary-client requested max 100 → selected 18 mm with minimum 3 mm,
and exact previous-runtime recipe parity. Receipt:
`/Users/gardnervickers/src/github.com/gardnervickers/chipwise/.cache/fusion-native/stepdown-cap-9f4ec919da7952c7/activation-candidate/activation-core-readback.json`
SHA `60dc0151a80363ddae6a1485d5478b74a573efd5384833a8cb3958394d5b930e`.
Fresh coherent peer release/current-document API readback and independent
installed Astra readback are still pending. Do not treat pure installed-client
checks as live-document or visual acceptance. Preserve all peer-owned source
and three fixture corrections pinned by `/Users/gardnervickers/src/github.com/gardnervickers/chipwise/.cache/fusion-native/stepdown-cap-9f4ec919da7952c7/activation-candidate/activation-plan.json`;
retain the previous bundle/backups, with fresh action-specific hold/ACK needed
for rollback. This update writes only tracker/status metadata; published
browser 29da, source/site, examples/assets, runtime files and Fusion/controller
state are unchanged by this worker. No network, commit or push action occurred.

Final stepdown-cap outcome — peer API activation/coherent release passed:
all four retained aliases were asserted before release, two handlers restored,
editor closed, busy/maintenance false, and all 11 operations freshly ready
without errors. CAM fingerprint matches the new hold exactly; no Apply, save
or restart occurred. Live receipt:
`/private/tmp/chipwise-stepdown-cap-live-readback.json`
SHA `effbe7fc04723b3291758696190fad5a9ce6a797e221bf19d02353ddd6795245`.
Resolved `tool_values` stickout is 20 mm, distinct from raw LB 28 mm and
flutes 26 mm. It caps/selects the current four contours requested at 26 mm to
20 mm; adaptive maximum ceilings 20.8 mm are capped to 20 mm, with selected
DOC allowed to be lower. This is resolved model geometry, not certification
of a physical tool measurement. Prior depth-ramp source/live probes remain
historical and must not replace this current operation state.

Independent installed readback PASS:
`/private/tmp/chipwise-stepdown-cap-independent-installed-readback-20261107-r3.json`
SHA `30867fcaf5e2499e20bf5d35033cd3d4323737b81610df6998b6eae4ba7f6b5a`.
It verifies two configs, 220 retained bundle files, 22 protected inputs,
backups, consumed ACK, scripts and native probes. Runtime remains 1a538e7f,
native source 8c / binary 1101. Validation remains 1071 Python passed /
4 stale-fixture failures / 5 expected failures in the recorded full run,
followed by four passing focused checks after three fixture-only corrections;
32 focused native checks passed. No full-green rerun is claimed.
Current-document API evidence does not establish visual or physical
acceptance. Rollback still requires a fresh action-specific peer hold/ACK.
Browser app 29da / WASM 02a, examples/assets and frozen source/site remain
unchanged. This final status update touched only tracker/preview metadata,
with no runtime, Fusion/controller, network, commit or push action.
