# Run 33c free-heading bite probe: source as run (reference only)

This is the offline scratch source exactly as run for run 33c. It is not built and not wired into the planner; it is a reference for the field-guided stepper trial. Only files that differ from the crate are here. New: `src/plan/bites/{mod.rs,route.rs}`. The rest are the scratch copy's versions of existing files (CLI wiring and replay hooks). Paths mirror `cam/spikes/s5-front/`.

- CLI entry: `s5 bites <input> <output>` → `plan::bites::run` (`src/plan/bites/mod.rs`).
- Stepping core, in `Search` in `src/plan/bites/mod.rs`:
  - `step`: one certified chord from a pose and heading prior, or a refusal;
  - `slide`: clamps to the legal boundary inside the band;
  - `check`: section and scheduled-stock load and climb certificates;
  - `bite`: chains steps until refusal.
- Station order and exact retrace: `src/plan/bites/route.rs`.
- `drivers/`: Python drivers as run (absolute /private/tmp paths).

Report: `../closed.md`. Independent verification: all seven claims MATCH.
