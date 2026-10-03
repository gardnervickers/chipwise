# LinuxCNC Fusion post

`linuxcnc-probing.cps` is the canonical Fusion post, migrated unchanged from `mymill` with its selected-path Git history. Autodesk copyright notices remain intact.

The controller's `subroutines/fusion_probing/`, INI/HAL, probe selection, and machine configuration remain in the mill repository. The post emits calls to those macros; it does not install them. Keep their parameter contracts aligned when changing the post.

## Installation

The macOS local Fusion Posts library links `linuxcnc-probing.cps` to this file. In Fusion's Post Library select the local LinuxCNC probing post. Existing NC Program selections may retain their previously selected location: reselect this local post before posting. The old mill checkout path forwards here for compatibility.

## Validation

```sh
REQUIRE_AUTODESK_POST_ENGINE=1 nix develop -c python -m pytest tests/test_fusion_post_output.py tests/test_fusion_post_static.py -rx
```

Tests use Autodesk's installed post engine and licensed offline benchmarks. Two frozen macro files under `tests/fixtures/fusion_post/macro-contracts/` check emitted argument contracts without requiring the mill checkout; actual controller macro tests stay in mymill. Do not deploy those fixtures.

The [existing review](review-2026-10-02.md) documents five strict expected failures: inch probing units, manual tool identity, probe T99 routing, rigid-tapping default, and fractional WCS. This move makes no behavioral fixes and does not establish live CAM or machine acceptance.
