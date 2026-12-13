# CAM library conventions

## Crates and dependencies

The [kernel map](../../../docs/kernel.md) describes responsibilities.
[Layer declarations](../../../crates/layers.toml) and the [dependency checker](../../../scripts/check_crate_layers.py) define permitted dependencies.
Strategies share planning through camcore. Lower layers can accept queries from callers without depending on a particular host.

## Planning contracts

- Use millimetres, millimetres per minute, and seconds. Use radians for angles
  in library math and degrees for rotary machine joint values, following
  `chipwise-kinematics`. Use `f64` throughout planning, including geometry
  and intermediate values.
- Keep geometry, stock, and canonical toolpaths in a right-handed part frame.
  The tool axis is a unit vector from the tip toward the spindle. Machine
  coordinates enter during lowering.
- Produce identical bytes for the same inputs at any thread count. Keep
  `HashMap` and `HashSet` iteration out of outputs, using `BTreeMap` or sorted
  vectors. Parallel work must reduce in a fixed order.
- Library APIs must never panic on bad input. Return typed `PlanError`-style errors that carry
  the operation, stage, part-frame location, and a machinist-readable message.
  Surface reachability, travel, winding, and collision errors during planning.
- Use `chipwise_geom::tolerance`. Start with the finishing budget (0.010 mm)
  or roughing budget (0.05 mm), scale the budget as needed, and sample and fit
  within each stage's share. Record deviations in millimetres, including the
  linear effect of tool-axis interpolation. Record and merge take the maximum
  within each stage. Sum across stages and check against the budget.
- Treat axis count as machine data. Reserve axis-count names in types, modules,
  and functions for machine definitions.
- Keep an MIT attribution header on ported camlib code naming the upstream
  source file and commit. Keep the library free of C and C++ dependencies.
  Keep unsafe code out of planning.
