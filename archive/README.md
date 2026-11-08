# WIP source preservation checkpoint

This appendix preserves source variants from twelve managed worker checkouts. It is historical source, not a supported active product or a runtime deployment plan. Full suites were not run for this checkpoint.

The local main history has three roles: checkpoint A preserves the primary checkout, checkpoint B merges the published main at 8b517f052b5b1188afd4f25f822bb5493ed3486c and records the coherent browser candidate, and the following scope commit retains the Rust feeds backend and Fusion add-ins. This appendix is removed from the active Fusion-only tree after preservation. Existing other branches are unchanged.

Use checkpoint-inventory.json to reconstruct a worker source tree from its recorded base commit. Each changed path refers to the primary checkpoint A, candidate checkpoint B, or a sparse overlay path in this appendix; verify SHA-256 and restore the executable flag. Generated and runtime-owned paths are deliberately excluded. The primary checkpoint is B's first parent and the candidate source is B's containing tree. Both checkpoints retain their original source files under their original paths.

Downloaded vendor dependencies remain excluded. Their reviewed pins, patches and licenses are retained. Source checks, historical fixture receipts and archived example geometry do not establish live Fusion behavior or physical machining acceptance.
