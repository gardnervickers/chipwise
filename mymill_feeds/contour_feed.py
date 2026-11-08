"""Conservative load envelope and explicit feed reference for circular finishes."""
from __future__ import annotations

import math
from dataclasses import dataclass

from .native_calculations import planar_circular_feed


def _positive(value, name):
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) or value <= 0:
        raise ValueError(f"{name} must be finite and positive")
    return float(value)


@dataclass(frozen=True)
class InternalFinishPlan:
    contour_diameter_mm: float
    cutter_diameter_mm: float
    radial_stock_mm: float
    effective_woc_mm: float
    geometry_fingerprint: str

    def feed(self, peripheral_feed_mm_min, max_feed_mm_min):
        conversion=planar_circular_feed(feed_mm_min=peripheral_feed_mm_min,input_reference="contour",
            contour_diameter_mm=self.contour_diameter_mm,cutter_diameter_mm=self.cutter_diameter_mm,
            side="internal",max_feed_mm_min=max_feed_mm_min)
        if not conversion.within_feed_limit:
            raise ValueError("Circular tool-center feed exceeds the machine limit")
        return {**conversion.as_dict(),"status":"converted","output_reference":"tool_center_xy",
                "controlling_contour_diameter_mm":self.contour_diameter_mm,
                "assumed_radial_stock_mm":self.radial_stock_mm,"modeled_woc_mm":self.effective_woc_mm,
                "geometry_fingerprint":self.geometry_fingerprint,
                "physics_reference":"conservative_linear_equivalent_at_peripheral_feed",
                "load_and_mrr_are_conservative_estimates":True,"incoming_stock_measured":False}


def internal_finish_plan(geometry, *, cutter_diameter_mm, radial_stock_mm):
    """Prepare a known internal circle; absent geometry keeps legacy API behavior.

    The adapter proves the contact circle and native tool side. Incoming stock
    remains an explicit assumption. The annular area per center-path length is
    used as an equivalent radial width (Sandvik internal circular-milling ae).
    Solving a linear cut at that width AND peripheral feed is a conservative
    load envelope: its MRR is not the programmed center-path MRR. Keeping the
    model result and applied feed references separate prevents false precision.
    """
    if geometry is None:return None
    if not isinstance(geometry,dict):raise ValueError("Finishing contour geometry must be an object")
    if geometry.get("status")=="linear":
        return None
    if geometry.get("status")!="circular":
        raise ValueError("Finishing contour geometry is unresolved: "+str(geometry.get("reason") or "read the operation again"))
    if geometry.get("side")!="internal":
        raise ValueError("Circular finishing currently requires a verified internal contour")
    diameter=_positive(geometry.get("contact_diameter_mm",geometry.get("controlling_diameter_mm")),"Contact contour diameter")
    cutter=_positive(cutter_diameter_mm,"Cutter diameter")
    stock=_positive(radial_stock_mm,"Incoming radial finish stock")
    if diameter-2*stock<=cutter:
        raise ValueError("Circular finishing requires an existing hole wider than the cutter after the declared finish stock")
    width=stock*(diameter-stock)/(diameter-cutter)
    if not math.isfinite(width) or not 0<width<=cutter:
        raise ValueError("Circular finish engagement is outside the supported cutter envelope")
    fingerprint=geometry.get("fingerprint")
    if not isinstance(fingerprint,str) or not fingerprint:
        raise ValueError("Circular finishing requires source geometry identity")
    return InternalFinishPlan(diameter,cutter,stock,width,fingerprint)
