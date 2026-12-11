"""Python ramp result serialization."""
import json

from mymill_feeds.ramp_feed import estimate_shallow_ramp_feed, select_ramp_feed


def test_ramp_adapter_restores_tuples_and_serializes_to_json():
    common = dict(axial_feed_ceiling_mm_min=75., ramp_angle_deg=1.5, machine_feed_ceiling_mm_min=1000.)
    selected = select_ramp_feed(cutting_feed_ceiling_mm_min=250., **common)
    estimated = estimate_shallow_ramp_feed(slotting_feed_mm_min=250., ramp_capable=True, **common)
    for result in (selected, estimated):
        assert isinstance(result.limiting_factors, tuple)
        encoded = json.dumps(result.as_dict(), allow_nan=False)
        assert json.loads(encoded)["limiting_factors"] == list(result.limiting_factors)
