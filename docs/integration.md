# Validation reference

A passing check describes a particular input and build. It cannot establish physical machining acceptance, controller blending or machine calibration.

| Evidence | Coverage |
| --- | --- |
| [Layer checker](../scripts/check_crate_layers.py) | Compares Cargo dependencies with [declared layers](../crates/layers.toml). |
| [Ratchets](../scripts/ratchets.py) | Detects changes in counts of restricted patterns, including concrete stock types and settings literals. |
| [Preflight](../scripts/preflight.py) | Selects checks by changed paths. A scoped pass covers only the checks selected for that change. |
| [Rust tests](../scripts/rust_tests.py) | The gate excludes the [slow list](../scripts/slow-tests.txt). Slow and all tiers also cover [release oracles](../scripts/release-oracles.txt). |
| [Suite rules](../scripts/suite_rules.py) | Defines timing budgets, enforcement flags and slow-list limits. A reported duration can exceed a budget while enforcement is disabled. |
| [CAM metrics](../cam/acceptance/metrics/README.md) | Measures geometric and motion properties against defined cases. Results depend on resolution and tolerances. |

The project flake supplies the development environment. On NixOS, `~/src/github.com/gardnervickers/chipwise-wt/bin/chipwise-build` provides isolated, cached build slots. `chipwise-status` in the same directory reports occupancy. Cargo's `quick` and `ci` profiles have separate build products.

[Integration tooling](../scripts/integrate.sh) operates on commits. A result for a branch alone says nothing about concurrent changes to its dependencies. The relevant evidence for combined changes is the result on the combined tree.
