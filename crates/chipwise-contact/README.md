# Chipwise contact

## Clearance

`chipwise_contact::clearance` provides cutting gouge, component clearance,
swept certificates, and accessibility queries. Build a `ClearanceScene` from
named part, fixture, stock, and machine obstacles. Inputs and witnesses use
part-frame millimetres, with the tool axis pointing toward the spindle.

Use `ClearanceChecker` when a planner needs both gouge and collision checks.
For swept motion, `SweepStatus::Clear` certifies the full move. Pose reports
carry sampled witnesses and conservative bounds. See the clearance module
documentation for the surface rules and the kinematics and stock interfaces.
