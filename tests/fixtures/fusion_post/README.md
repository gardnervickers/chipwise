# Autodesk post benchmarks

Unmodified binary CNC intermediate inputs from Autodesk's
[cam-posteditor repository](https://github.com/Autodesk/cam-posteditor/tree/c95cce0a6e9f5f48e163a7e6d26a9d005fde85e5/vs-code-extension/res/CNC%20files),
revision `c95cce0a6e9f5f48e163a7e6d26a9d005fde85e5`.
License: accompanying `LICENSE.txt`.

| Local file | Original path under `vs-code-extension/res/CNC files/` |
| --- | --- |
| toolchange.cnc | Milling/2D/toolchange.cnc |
| tapping.cnc | Milling/Drilling/right tapping.cnc |
| probe_bore.cnc | Probing/WCS/PWCS Bore with override.cnc |
| probe_rectangle.cnc | Probing/WCS/PWCS Rectangle block.cnc |

Run `nix develop -c python -m pytest tests/test_fusion_post_output.py -rx`.
Set `AUTODESK_POST_ENGINE` to Autodesk's `post` executable if automatic discovery
does not locate it. Engine tests explicitly skip without the proprietary engine;
a green run containing skips is not output coverage. No engine is redistributed.
Set `REQUIRE_AUTODESK_POST_ENGINE=1` in an engine-equipped CI/job to fail if
the engine disappears. Use `--runxfail` to expose the known defects as failures.

These benchmarks use inches, probe T4, and output WCS 0. Tests that need a valid
output WCS append a temporary callback adapter changing only that parameter to
1. The manual-tool case adapts the `writeToolCall` callback's input; native Tool
properties are read-only. These adaptations are described in the test code.
Tests invoke the repository's complete post through Autodesk's engine, inspect
output and errors, and retain current review defects as strict expected failures.
They do not run LinuxCNC, simulate contact, or establish physical safety.

`macro-contracts/` contains frozen interface fixtures from mymill at extraction (2026-10-03). They are not controller deployment files and are not Autodesk benchmark inputs.
