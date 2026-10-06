# Helical feed references

`mymill_feeds.path_feed.helical_circular_feed` converts feeds for a constant-radius,
constant-pitch helix in XY with Z travel. It is a kinematic utility; it does not
select a cutting feed or establish whether a tool can bore a particular hole.
The existing `planar_circular_feed` API remains unchanged.

Supply the actual contact-contour diameter and engaged cutter diameter. Internal
motion subtracts the cutter diameter to obtain the tool-center diameter; external
motion adds it. The internal center diameter must be positive. Pitch is signed
Z travel in millimeters per complete **path orbit**, not spindle revolution.

The required `input_reference` is one of `contour_xy`, `contour_3d`,
`tool_center_xy`, or `tool_center_3d`. XY means projected planar advance; 3D means
length along the helix. For diameter D and pitch p, each orbit has projected
length πD and 3D length hypot(πD, p). Dividing the selected reference length by
its feed gives a common orbit time. Every returned speed uses that time. Z speed
retains the pitch sign. A supplied tool-center 3D feed passes through exactly,
preventing a second correction. `applied_multiplier` maps input feed to final
3D tool-center feed.

The result includes all four feeds, signed axial feed, and orbit time.
`max_feed_mm_min` checks total 3D tool-center speed. The optional
`max_axial_feed_mm_min` checks the magnitude of Z speed; when absent,
`within_axial_feed_limit` is null, not true. Neither cap clamps the requested
motion. These checks do not include XY axis limits, acceleration, jerk, or
controller blending.

For example, a center circumference of 30 mm and pitch of 40 mm gives a 50 mm
helix per orbit. A total feed of 500 mm/min gives XY feed 300 mm/min, Z feed
400 mm/min, and an orbit time of 0.1 minutes. A negative pitch reverses Z only.
Zero pitch reduces to the planar circular conversion.

LinuxCNC's ordinary units-per-minute feed is the controlled-point speed in XYZ
([controller documentation](https://linuxcnc.org/docs/stable/html/gcode/machining-center.html#_feed_rate)).
Fusion parameter and postprocessor mappings have not been verified, so this API
is not automatically applied by the dashboard. Callers must establish the feed
reference and pitch convention before adopting it.

No cutting-load model is implied: bottom-edge engagement, chip evacuation,
allowable ramp angle, tool center-cutting capability, entry geometry, and actual
contact on V-bits/ball-nose tools still require separate inputs and models.
