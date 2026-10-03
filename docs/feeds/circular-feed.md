# Planar circular feed conversion

`mymill_feeds.path_feed.planar_circular_feed` provides an explicit conversion for constant-radius planar peripheral milling. It is available to the Fusion adapter but is not automatically applied by the panel or engine.

For actual contact-contour diameter D and engaged cutter diameter d, the contour-to-tool-center feed multiplier is `(D - d) / D` internally and `(D + d) / D` externally. Internal contours require D greater than d. These relationships agree with [Harvey Performance's circular interpolation formulas](https://www.harveyperformance.com/in-the-loupe/machining-circular-tool-paths/).

```python
from mymill_feeds.path_feed import planar_circular_feed

feed = planar_circular_feed(
    feed_mm_min=600,
    input_reference="contour",
    contour_diameter_mm=20,
    cutter_diameter_mm=10,
    side="internal",
    max_feed_mm_min=6000,
)
assert feed.tool_center_feed_mm_min == 300
assert feed.within_feed_limit
```

Use `input_reference="tool_center"` for an already programmed center-path feed. That input passes through unchanged, while the result reports the equivalent contour advance. This convention is mandatory; the function never guesses whether CAM has already compensated.

The result reports both feed references, tool-center path diameter, the geometric ratio and applied multiplier. `within_feed_limit` checks the converted center feed against the supplied limit, without silently clamping it. A false result must block adoption or trigger a separate recalculation. It is not a comprehensive cut-validity flag.

The adapter must establish the actual contact contour, engaged cutter diameter and feed convention. Confirm CAM/post/controller compensation ownership before applying the conversion. A nominal bore diameter alone may be insufficient when stock remains. Do not overwrite the engine feed and reuse its MRR/load values as though they described a different engagement model.

This function does not calculate helix pitch, axial entry loads, varying stock engagement, cutter compensation behavior, per-axis acceleration or finish quality. Helical boring remains separate work. Tests independently compare contour and center-path traversal time, exercise both feed references, and check geometry and feed-cap failures.
