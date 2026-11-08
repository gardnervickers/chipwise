"""Calculation entry points shared by Fusion's panel and recipe adapters.

Only these boundaries select the native transport. The Python model modules
remain import-compatible and available as independent compatibility references.
"""
from . import calculator, cutting_speed, drill_feeds, facing_limits, holemaking, operation_modes, path_feed, ramp_feed
from .native_backend import native

calculate = native(calculator.calculate)
resolve_defaults = native(calculator.resolve_defaults)
resolve_automatic_surface_speed = native(cutting_speed.resolve_automatic_surface_speed)
generic_drill_feed = native(drill_feeds.generic_drill_feed)
resolve_facing_limits = native(facing_limits.resolve_facing_limits)
resolve_operation_mode = native(operation_modes.resolve_operation_mode)
adaptive_ramp_feed = native(ramp_feed.adaptive_ramp_feed)
calculate_tapping = native(holemaking.calculate_tapping)
calculate_reaming = native(holemaking.calculate_reaming)
calculate_thread_milling = native(holemaking.calculate_thread_milling)
deep_hole_derating = native(holemaking.deep_hole_derating)
planar_circular_feed = native(path_feed.planar_circular_feed)
