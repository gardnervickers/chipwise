from mymill_feeds.batch import calculate_batch


def request():
    return {
        "strategy": "adaptive2d",
        "aggressiveness": 50,
        "max_doc_mm": 3,
        "max_woc_mm": 1.27,
        "material": "aluminum",
        "machine_profile": "mymill",
        "tool": {
            "type": "flat end mill",
            "BMC": "carbide",
            "unit": "millimeters",
            "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18, "LB": 25},
        },
    }


def test_batch_isolates_failed_calculation_and_preserves_revision():
    bad = request()
    bad.update(max_doc_mm=100, min_doc_mm=100)
    result = calculate_batch(
        [
            {"id": "bad", "fingerprint": "a", "revision": "v1", "request": bad},
            {"id": "good", "fingerprint": "b", "revision": "v2", "request": request()},
        ]
    )
    assert not result[0]["payload"]["ok"] and result[1]["payload"]["ok"]
    assert result[1]["revision"] == "v2"


def test_batch_machine_overrides_do_not_expand_setup_limits():
    r = request()
    r["machine_limits"] = {"max_rpm": 2200, "max_feed_mm_min": 500}
    r["machine_overrides"] = {"max_rpm": 4000, "max_feed_mm_min": 2000}
    result = calculate_batch([{"id": "a", "fingerprint": "f", "request": r}])[0][
        "payload"
    ]
    assert (
        result["result"]["rpm"] <= 2200.00001
        and result["result"]["feed_mm_min"] <= 500.00001
    )
    r["machine_overrides"] = {"max_rpm": float("nan")}
    assert not calculate_batch([{"id": "a", "fingerprint": "f", "request": r}])[0][
        "payload"
    ]["ok"]
