# Cross-platform comparison data (x86_64)

Side branch with x86_64 reference data for comparing Chipwise output
on aarch64 (macOS). It shares no history with `main`, and nothing here
is meant to merge.

## mold flat-finish target (`x86/mold-flat_finish-c4c5.json`)

These are the raw resolved values for the mold/top flat-finish target
`top-flat_finish-c4c5dd7eb1aa8c2b`. On aarch64, its capture summary
sums differ by +8.9386 (about 6e-4 relative). The file holds:

- `targets`: the `target_resolution` capture's resolved geometry for
  `mold/top/default/…` and `mold/top/flat_finish/retarget/…`.
- `cutting`: the `cutting_capture` target, calculate output and
  updated calculated/params/readouts/regions for each material and
  machine. A repeated target is replaced by a note.

The values were dumped at `claude/capture-stable` cfb207b5 (main
d6c1cf39 plus the capture commits). A temporary, uncommitted hook in
`Capture::record` (target_resolution) and `Capture::job_case`
(cutting_capture) wrote the raw JSON when the case name started with
`mold/top/`.
