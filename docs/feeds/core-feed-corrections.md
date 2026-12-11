# Core feed correction contract

The engine can now control radial chip thinning independently of the operation strategy. This is an additive Python API for CAM adapters; it does not enable new Fusion operations or change the existing panel.

Pass `radial_chip_thinning` to `calculate(...)` or `CutConstraints`:

- `None` (default): `calculate(...)` uses the strategy's `resolved_radial_chip_thinning`, which is the profile's `radial_chip_thinning` when set and otherwise on for adaptive and finishing strategies, off for the rest. `CutConstraints` built directly for the engine fall back to their `adaptive` flag.
- `True`: enable radial correction for milling, including non-adaptive strategies.
- `False`: disable radial correction, for example when CAM owns that adjustment.

Drilling never receives radial compensation. At or above half-diameter radial engagement the radial feed multiplier is one, even when correction is enabled. The existing ballnose axial correction remains independent; disabling radial correction does not disable that axial model.

## Result diagnostics

`CutResult.feed_diagnostics` is serialized as an additive object by `as_dict()`:

- `feed_per_revolution_mm`: programmed advance per revolution.
- `feed_per_tooth_mm`: programmed advance per tooth for milling; null for drilling, whose input is feed per revolution.
- `radial_chip_thinning_enabled`: resolved policy, distinct from whether engagement actually requires a multiplier above one.
- `radial_feed_multiplier` and `axial_feed_multiplier`: applied feed multipliers. Their product multiplies input chipload to produce `adjusted_chipload_mm`.

Existing result keys and calculations are preserved. The legacy `feed_correction_factor` is the reciprocal of that combined multiplier, not the feed multiplier itself. Diagnostics are absent (`None`/JSON null) for early invalid-input results.

## Chipload meaning and adapter responsibility

The existing input `chipload_mm` is the baseline advance before the selected corrections. With radial correction enabled for a flat end mill, it represents the desired maximum chip thickness in the simplified constant-engagement model. With correction disabled it is the programmed feed per tooth. It is not an independently measured chip thickness.

For example, a three-flute cutter at 2,000 RPM with input chipload 0.025 mm and 10% radial engagement has a radial factor of 0.6. Enabling compensation yields a programmed feed per tooth of 0.041667 mm and feed of 250 mm/min; disabling it yields 0.025 mm/tooth and 150 mm/min.

Choose a single owner for each compensation before adopting the override. If CAM later modifies the feed, the calculator's load and feed-limit checks describe only the engine output, not the post-correction toolpath. This API does not model circular travel, helix pitch, stock-dependent engagement or ballnose contact bands. Those require separate operation inputs and validation.

The [Rust evaluator](../../crates/chipwise-feeds/src/engine.rs) computes corrections. See [cutting physics tests](../../crates/chipwise-feeds/tests/cutting_physics.rs) and the [command evaluator design](command-evaluator.md).
