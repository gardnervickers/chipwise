# Dexel stock kernel

Part-frame stock as three Cartesian dexel grids: rays with removal history,
tool sweeps, the planning kernel (`stock::planning`), and comparison of the
result with a part mesh. The crate has no G-code, controller or machine
kinematics dependency.

Two layers build on it:

- `chipwise-stockview` wraps `stock::planning::PlanningStock` as the planning
  stock that strategies query and commit to.
- `chipwise-sim` replays timed joint moves on it through
  `stock::MachineMoves`, and re-exports this crate's `stock`, `part`, `sweep`
  and `tool` modules.

The model, its spacing and its geometric error are described in the
[volumetric stock library notes](../chipwise-sim/README.md).
