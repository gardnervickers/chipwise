# Chipwise

## Direction (November 2026)

Chipwise is moving off Fusion 360. The goal is our own STEP to CAM pipeline with a fast web page:
open a STEP file, get the CAM done, watch a cutting simulation, save G-code for the LinuxCNC mill.

```
part.step ─▶ specify-core ─▶ step2cam plan ─▶ chipwise cutting data ─▶ camlib ─▶ LinuxCNC G-code
             (features,       (stock, setups,   (rpm, feed, stepdown,     (toolpaths, stock
              mesh)            operations)        stepover per op)          checks, post)
                                   └──────────── web page: view, tune, simulate, save ────────────┘
```

- **specify-core** ([pzfreo/specify-core](https://github.com/pzfreo/specify-core), Apache-2.0)
  reads STEP and recognises features. It ships as WebAssembly, so it runs in the browser.
- **step2cam** ([pzfreo/step2cam](https://github.com/pzfreo/step2cam), Apache-2.0) turns features
  into a JSON plan and camlib jobs. We keep our own copy under `stepcam/` and send fixes upstream.
- **camlib** ([stevecad/camlib](https://github.com/stevecad/camlib), MIT, Rust) makes, checks and
  posts the toolpaths. It is pinned by commit; it is not on PyPI.
- **chipwise** (`mymill_feeds/`) chooses the cutting data. step2cam's tool library has one fixed
  feed and speed per tool; replacing that with chipwise per operation (later per move, from real
  engagement) is the point of this project.

Priorities, in order: a page that works end to end on real parts, then speed (the page must feel
instant; do the heavy work in WebAssembly and workers, never block the UI thread), then better
toolpaths (adaptive roughing, finishing passes), then 4th-axis indexing (A about X).

The plan doc: https://claude.ai/artifact/B9zNXU4sqU2uNCwTs5wWhH

### What changes

- **Tools:** the Fusion tool library stops being the source of truth once the page cuts real
  parts. Tools move to a library file in the mymill config (step2cam's geometry and holder
  fields plus chipwise's). LinuxCNC `tool.tbl` stays a read-only cross-check of numbers.
- **Post:** camlib's LinuxCNC post replaces `posts/linuxcnc/*.cps`. Match the .cps tool-change,
  probing and coolant behaviour in camlib's machine settings before cutting metal.
- **Fusion add-ins** (`fusion_addins/`) keep working until the page replaces them. Don't add
  features to them.

### Known gaps

step2cam cuts only what it recognises (holes, counterbores, slots, threads, facing) plus roughing
of the whole part from the mesh. No finishing passes, no user-picked contours or chamfers, no
rotary axis, LinuxCNC in mm only. camlib has no rotary support yet (its roadmap Phase 5).

## Working rules

- Work from the latest `origin/main`. Rebase onto it and push straight to `main`. No pull
  requests, never force-push.
- Run tests with `nix develop -c python -m pytest -q`. Python import names and Fusion add-in IDs
  remain stable for compatibility.
- Reusable calculator code lives in `mymill_feeds/`; it must stay free of Fusion and browser APIs
  so both the add-ins and the web page can use it.
- Machine configuration, calibration and live tool catalogs belong to the external mymill
  checkout selected with `FUSION_CAM_CONFIG_ROOT`. Never deploy or edit LinuxCNC runtime files
  during ordinary utility work. Test fixtures are frozen examples, not live machine configuration.
- Nothing here proves a program safe on the machine. Simulate, dry-run above the part and
  single-block the first run of anything new.
