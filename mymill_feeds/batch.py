"""Calculate independent jobs in input order, retaining per-job errors."""

import math

from .panel_cli import calculate_operation
from .parallel import default_workers, run_in_order

# A worker process takes about as long to start as a few calculations, so a
# batch only spreads over workers when it holds enough operations to gain.
PARALLEL_BATCH_SIZE = 12


def calculate_batch(jobs, workers=None):
    """Each job's result, in order. Jobs are independent, so a large batch runs in worker processes."""
    if workers is None:
        workers = default_workers() if len(jobs) >= PARALLEL_BATCH_SIZE else 1
    return run_in_order(_calculate_job, [(job,) for job in jobs], workers)


def _calculate_job(job):
    try:
        request = dict(job["request"])
        limits = dict(request.get("machine_limits", {}))
        for key, value in request.pop("machine_overrides", {}).items():
            if key not in {"max_rpm", "min_rpm", "max_feed_mm_min", "spindle_power_kw"}:
                raise ValueError("Unknown machine limit")
            value = float(value)
            if not math.isfinite(value) or value <= 0:
                raise ValueError("Machine limits must be finite and positive")
            if limits.get(key) and limits[key] > 0:
                value = (
                    max(value, limits[key])
                    if key == "min_rpm"
                    else min(value, limits[key])
                )
            limits[key] = value
        request["machine_limits"] = limits
        payload = calculate_operation(request)
    except Exception as error:
        payload = {"ok": False, "error": str(error), **getattr(error, "payload", {})}
    return {
        "id": job["id"],
        "fingerprint": job["fingerprint"],
        "revision": job.get("revision"),
        "payload": payload,
    }
