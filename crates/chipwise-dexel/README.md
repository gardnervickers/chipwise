# Dexel stock kernel

Part-frame stock as three Cartesian dexel grids: rays with removal history,
tool sweeps and the planning kernel (`stock::planning`). The crate has no
G-code, controller or machine kinematics dependency, and it judges nothing:
a `stock::SweptStock` is a blank and the sweeps that cut it.

Two layers build on it:

- `chipwise-stockview` wraps `stock::planning::PlanningStock` as the planning
  stock that strategies query and commit to.
- `chipwise-sim` replays timed joint moves on it through
  `stock::MachineMoves`, and judges the swept stock against a part in its
  `verdict` module. It reads the stock through `SweptStock`'s read-only
  interface: the grid, the material at a cell, the runs along a ray and the
  removal behind each cut run.

The model, its spacing and its geometric error are described in the
[volumetric stock library notes](../chipwise-sim/README.md).
