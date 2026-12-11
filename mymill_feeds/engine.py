"""Typed Python interface to the Rust feeds calculator."""
from __future__ import annotations

from dataclasses import asdict

from .models import CutResult, RecommendationRequest
from .profiles import load_tool_family_profile
from .native_backend import invoke


class NoValidCutError(RuntimeError):
    def __init__(self, message: str, best_attempt: CutResult | None = None):
        super().__init__(message)
        self.best_attempt = best_attempt


def request_snapshot(request: RecommendationRequest) -> dict:
    snapshot = asdict(request)
    snapshot["family"] = asdict(load_tool_family_profile(request.tool.family))
    snapshot["provenance"] = {}
    return snapshot


def evaluate_cut(
    request: RecommendationRequest,
    *,
    surface_speed_m_min: float,
    chipload_mm: float,
    woc_mm: float,
    doc_mm: float,
) -> CutResult:
    point = dict(surface_speed_m_min=surface_speed_m_min, chipload_mm=chipload_mm,
                 woc_mm=woc_mm, doc_mm=doc_mm)
    return invoke("evaluate_cut", {"request": request_snapshot(request), "point": point}, CutResult)


def recommend_cut(request: RecommendationRequest) -> CutResult:
    return invoke("recommend_cut", request_snapshot(request), CutResult)
