# Native feeds regression cases

These JSON cases preserve the migration corpus at the retirement of the Python solver.
The historical oracle hashes identify the original inputs. The maintained tests run
directly in Rust in crates/chipwise-feeds/tests/parity.rs. Add new mathematical
checks in Rust with independent expected values. When an intentional change affects
a frozen case, review the changed fields against the model before updating them.

Each document has `schema_version`, `oracle`, `tolerances` and `cases`. Every case
has a stable `id`, `kind`, explicit `input`, and `expected`. Successful API calls
produce `expected: {ok: true, result: ...}`. Raised errors produce
`expected: {ok: false, error: {type, message, best_attempt?}}`. A calculation API
which returns an unsuccessful `CalculationOutcome` still has `ok: true`; its
`result.error`, absent cut and optional best attempt preserve that API behavior.
Python dataclasses are serialized without adding computed properties. Rust
request DTOs additionally require a frozen `family` profile and `provenance`;
these are included in inputs and in `CalculationOutcome.request`.

Numbers permit relative error `1e-9` or absolute error `1e-11`, to accommodate
floating-point/libm arithmetic across native and WASM. This tolerance never
applies to validity, error categories, warning strings, violation-map keys,
nullability, array order, units, provenance, limiting constraints or the existence
of an output. These are exact. In particular, adjacent floating-point values at
deflection boundaries must retain the recorded feasible/infeasible category;
a close numeric result cannot excuse crossing a constraint. Error `type` is the
Python compatibility category, not a Rust implementation type name. Error
messages are recorded so callers can explicitly test their compatibility.

Coverage includes every bundled tool geometry, per-tooth and per-revolution
feeds, radial correction ownership, shallow ball/bull/chamfer geometry,
stepped tool stiffness, calibrated energy/holder compliance, power/torque/feed/
thrust/force/stress/cusp/life/deflection constraints, spindle range gaps/overlaps/
tie order, roughing and finishing policy boundaries, malformed finite inputs,
seeded optimizer success/failure and best attempts, workholding, default and
explicit/tool/strategy override precedence, drilling tables/deep holes/pilots,
tapping, reaming, thread milling/pass splitting, declared facing limits, planar
and signed-pitch helical feed references, ramp limits/ties/capability, and
adaptive-entry source preservation.

Non-finite JSON values are intentionally excluded: JSON cannot represent NaN or
infinity. Live Fusion Apply/Cancel, controller runtime and cutting acceptance are
outside these fixtures. The seeded search retains Python's algorithm and random
stream semantics; fixtures are deterministic examples, not a proof of global
optimality. New semantic changes require an intentional oracle version bump and
review, rather than simply refreshing expected outputs to fit Rust.
