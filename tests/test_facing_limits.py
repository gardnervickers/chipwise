"""Python facing result serialization."""
import json

from mymill_feeds.facing_limits import resolve_facing_limits
from mymill_feeds.models import Range


def test_facing_adapter_restores_ranges_and_serializes_to_json():
    limits = dict(chipload_mm=dict(minimum=.04, maximum=.1), max_axial_doc_mm=2,
                  source="Declared cutter / insert / aluminum data", basis="user_assumption")
    result = resolve_facing_limits(limits, aggressiveness=50, requested_max_doc_mm=9.6)
    assert isinstance(result.chipload_mm, Range)
    encoded = json.dumps(result.as_dict(), allow_nan=False)
    assert json.loads(encoded)["original_chipload_mm"] == limits["chipload_mm"]
