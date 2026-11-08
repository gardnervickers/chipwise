# STEP import panel: state fixture demo

**This is a STATE FIXTURE.** It has no STEP parsing, engine, workers, `ProjectStore` or Chipwise
session.

`demo.js` is a scripted stand-in host. It drives the real panel component
(`../src/ui/step-import-panel.js`) through every state, with timers and invented results. The only
real work it does is hashing a chosen file with SHA-256 in the browser. That makes reselecting the
same file match and a different file mismatch. All body lists, feature counts, plans and errors
are made up, and the page banner says so. Lengths in fixture messages, such as "6.6 mm holes", are
invented text. Neither the demo nor the panel checks STEP units or scale. Accepting real native
imports waits for the backend's unit qualification and for host integration; see "Units and
scale" in `../STEP_IMPORT_PANEL_API.md`.

## Serve

Serve `apps/web` so the demo can import `../src`. Port 8766 is reserved for this preview; the
browser review starts it.

```sh
nix develop -c python -m http.server 8766 --bind 127.0.0.1 --directory apps/web
# open http://127.0.0.1:8766/step-import-demo/
```

## What to try

- **Happy path.** Pick "One body, plans" and drop or choose any `.step`/`.stp` file, or use "Use
  fixture file". Choose a library, prepare, then open in the workspace. The workspace part is
  fixture only.
- **Body choice.** Pick "Three bodies, plans". Two bodies share the name "Plate", and nothing is
  preselected.
- **Correction path.** Pick "Plans only with the shop library", then prepare with "Example tools
  (sample)". The result is "Needs correction". Choose "Shop VMC library" and prepare again.
- **Errors and retry.** Pick "Can't be read", then use "Try again".
- **Cancel.** Use Cancel or Escape during any progress state. Late timers are dropped by the host,
  and the log shows "retired completion … dropped".
- **Library readiness.** Switch Libraries to Unavailable or Loading.
- **Reopen.** After a prepare, use "Reopen in a new session". Reselect the same file to see
  "Matches saved project", or a different one to see the mismatch.
- **Stale completion.** "Deliver a stale completion" hands the panel a ready state from an older
  epoch. The log shows `refused: stale-epoch`.
- **Jump to a state.** Shows each state directly.
- **Invalid files.** Drop two files, a `.txt` file or an empty `.step` to see the inline feedback.
