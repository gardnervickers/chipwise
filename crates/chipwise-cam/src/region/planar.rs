//! Match a working floor aperture to an entire placed wire, independently
//! of mesh ordering, then apply the physical width rule to the source.
use std::collections::BTreeSet;

use chipwise_geom::{Contour2, FaceId, Point2, Point3, PointIn, Region2, Seg2};
use haecceity::geom::{Curve, Surface};

use super::{Source, Span};
use crate::{CancellationToken, engine::OperationFrame};

pub(crate) struct Mouth {
    pub spans: Vec<Span>,
    pub contour: Contour2,
    // A complete circle has an authoritative radius, even if constructing
    // an endpoint from a rotated frame incurs floating point roundoff.
    circle: Option<f64>,
    error: f64,
}

impl Source<'_> {
    fn planar_wires(
        &self,
        selected: &BTreeSet<FaceId>,
        frame: OperationFrame,
        z: f64,
        inner: bool,
    ) -> Result<Vec<Mouth>, String> {
        let xy = |p| {
            frame
                .frame
                .inverse()
                .apply_point(PointIn::new(Point3::from_array(p)))
                .into_inner()
        };
        let normal = frame.axis.get();
        for &id in selected {
            let face = self.face(id)?;
            let Surface::Plane { frame: plane } = &face.surface else {
                return Err(format!("Face {} has no source floor plane.", id.0));
            };
            let outward = Point3::from_array(plane.z) * if face.reversed { -1. } else { 1. };
            if outward.distance(normal) > 1e-10 || (xy(plane.origin).z - z).abs() > 0.0005 {
                return Err(format!(
                    "Face {} is not on the requested floor plane.",
                    id.0
                ));
            }
        }
        let mut result = Vec::new();
        for spans in self.boundary(selected)? {
            let mut segments = Vec::new();
            let mut circle = None;
            let mut all_arcs = true;
            let mut error = 0_f64;
            for &span in &spans {
                let edge = self.edge(span);
                let (a, b) = if span.forward {
                    (edge.start, edge.end)
                } else {
                    (edge.end, edge.start)
                };
                let from = xy(a).truncate();
                let to = xy(b).truncate();
                let segment = match &edge.curve {
                    Curve::Line { .. } => {
                        all_arcs = false;
                        Seg2::Line { from, to }
                    }
                    Curve::Circle { frame: arc, radius } => {
                        let axis = Point3::from_array(arc.z);
                        if axis.cross(normal).length() > 1e-10
                            || (*radius <= 0.)
                            || (!edge.is_closed() && from == to)
                        {
                            return Err("Unresolved floor arc direction or plane.".into());
                        }
                        let center = xy(arc.origin).truncate();
                        let ccw = (span.forward == edge.same_sense) == (axis.dot(normal) > 0.);
                        let identity = (arc.origin, *radius, ccw);
                        all_arcs &= *circle.get_or_insert(identity) == identity;
                        for p in [from, to] {
                            error = error.max((center.distance(p) - radius).abs());
                        }
                        error = error.max(radius * axis.cross(normal).length());
                        Seg2::Arc {
                            from,
                            to,
                            center,
                            ccw,
                        }
                    }
                    // Unsupported outer wires do not invalidate independent
                    // analytic mouths. Every working hole still needs a match.
                    _ => {
                        if !inner {
                            return Err(
                                "Cannot establish the complete trim of a lower floor.".into()
                            );
                        }
                        segments.clear();
                        break;
                    }
                };
                segments.push(segment);
            }
            if segments.is_empty() {
                continue;
            }
            let contour = Contour2::new(segments, true, 1e-7).map_err(|e| e.to_string())?;
            if (contour.signed_area() < 0.) != inner {
                continue;
            }
            let sweep = contour.segments().iter().map(|s| s.sweep()).sum::<f64>();
            // The nominal diameter applies only to an actual circle.
            // A discrepancy larger than transform roundoff belongs in
            // the uncertainty envelope of the general measurement.
            let bounds = contour.bounds();
            let scale = bounds
                .min
                .abs()
                .max(bounds.max.abs())
                .max_element()
                .max(
                    frame
                        .frame
                        .inverse()
                        .apply_point(PointIn::new(Point3::ZERO))
                        .into_inner()
                        .length(),
                )
                .max(1.);
            let circle = circle
                .filter(|_| {
                    all_arcs
                        && error <= 128. * f64::EPSILON * scale
                        && (sweep.abs() - std::f64::consts::TAU).abs() < 1e-9
                })
                .map(|(_, radius, _)| radius);
            result.push(Mouth {
                spans,
                contour,
                circle,
                error,
            });
        }
        Ok(result)
    }
}

impl Mouth {
    /// Mesh vertices are rounded to 0.0001 mm on each axis. This is a
    /// correspondence check only. Never add it to the user's maximum.
    pub fn matches(&self, hole: &Contour2) -> bool {
        let tolerance = 0.0002 + hole.approximation().total_error_mm();
        let bounds = self.contour.bounds().expanded(tolerance);
        bounds.intersects(&hole.bounds())
            && hole.segments().iter().all(|s| {
                let p = s.from();
                self.contour.closest_point(p).distance(p) <= tolerance
            })
            && self.contour.segments().iter().all(|s| {
                let p = s.from();
                hole.closest_point(p).distance(p) <= tolerance
            })
    }

    /// Enclose the largest inscribed diameter just far enough to decide
    /// the inclusive comparison. Signed boundary distance is 1-Lipschitz.
    /// Every cell contributes an upper bound and its centre a witness.
    pub fn measure(&self, max: f64, cancel: &CancellationToken) -> Result<[f64; 2], String> {
        if cancel.is_cancelled() {
            return Err(crate::PLAN_CANCELED.into());
        }
        if let Some(radius) = self.circle {
            return Ok([2. * radius; 2]);
        }
        let area =
            Region2::from_contours(vec![self.contour.clone()], 1e-7).map_err(|e| e.to_string())?;
        let bounds = area.bounds();
        let scale = bounds.min.abs().max(bounds.max.abs()).max_element().max(1.);
        let reserve = self.error
            + self.contour.approximation().total_error_mm()
            + 128. * f64::EPSILON * scale;
        let global = (bounds.max - bounds.min).min_element() + 2. * reserve;
        let mut stack = vec![(bounds.min, bounds.max)];
        let mut visited = 0;
        let mut lower = 0.0_f64;
        let mut upper = 0.0_f64;
        while let Some((lo, hi)) = stack.pop() {
            if cancel.is_cancelled() {
                return Err(crate::PLAN_CANCELED.into());
            }
            visited += 1;
            let mid = lo.midpoint(hi);
            let d = area.signed_clearance(mid);
            lower = lower.max(2. * (d - reserve));
            if lower > max {
                return Ok([lower, global]);
            }
            let bound = global.min(2. * (d + reserve + mid.distance(hi)));
            if bound <= max {
                upper = upper.max(bound);
                continue;
            }
            if visited > 65536 || mid == lo || mid == hi || mid.distance(hi) <= reserve {
                return Ok([lower, global]);
            }
            let a = Point2::new(lo.x, mid.y);
            let b = Point2::new(hi.x, mid.y);
            let c = Point2::new(mid.x, lo.y);
            let e = Point2::new(mid.x, hi.y);
            stack.extend([(lo, mid), (mid, hi), (a, e), (c, b)]);
        }
        Ok([lower, upper])
    }
}

use crate::intent::{FloorPlane, OpeningWidth};

/// Bind lazily. An operation without a width-qualified aperture need not
/// load STEP. A second resolution after adding lower faces can encounter
/// the same physical rim on a level with a new set of selected faces.
pub(crate) struct Widths<'a> {
    part: &'a crate::Part,
    frame: OperationFrame,
    cancel: &'a CancellationToken,
    source: Option<Source<'a>>,
    planes: std::collections::BTreeMap<BTreeSet<FaceId>, Vec<Mouth>>,
    pub decisions: Vec<OpeningWidth>,
}

impl<'a> Widths<'a> {
    pub fn new(
        part: &'a crate::Part,
        frame: OperationFrame,
        cancel: &'a CancellationToken,
    ) -> Self {
        Self {
            part,
            frame,
            cancel,
            source: None,
            planes: Default::default(),
            decisions: Vec::new(),
        }
    }

    pub fn accepts(
        &mut self,
        plane: &FloorPlane,
        hole: &Contour2,
        max: f64,
    ) -> Result<Option<Contour2>, String> {
        if self.source.is_none() {
            self.source = Some(Source::new(self.part)?);
        }
        if !self.planes.contains_key(&plane.faces) {
            let mouths = self.source.as_ref().unwrap().planar_wires(
                &plane.faces,
                self.frame,
                plane.nominal_floor_z,
                true,
            )?;
            self.planes.insert(plane.faces.clone(), mouths);
        }
        let mut matches = self.planes[&plane.faces].iter().filter(|m| m.matches(hole));
        let (Some(mouth), None) = (matches.next(), matches.next()) else {
            return Err(format!(
                "No unique supported source trim for the opening on {:?}.",
                plane.faces
            ));
        };
        if let Some(decision) = self
            .decisions
            .iter()
            .find(|d| d.rim == mouth.spans && d.maximum_mm == max)
        {
            return Ok(decision.qualifies().then(|| decision.contour.clone()));
        }
        // A wire around an incomplete shell is not a physical mouth.
        // The prismatic resolver separately checks material above it.
        for &span in &mouth.spans {
            let Some(other) = self.source.as_ref().unwrap().mate(span)? else {
                return Err(format!("Missing neighbour at rim edge {}.", span.edge));
            };
            if plane.faces.contains(&other.face) {
                return Err("An internal seam cannot define a floor opening.".into());
            }
        }
        let [lo, hi] = mouth.measure(max, self.cancel)?;
        if !(lo.is_finite() && hi.is_finite() && lo <= hi && (hi <= max || lo > max)) {
            return Err(format!(
                "Opening width on {:?} lies in [{lo}, {hi}] mm. Cannot decide the {max} mm maximum.",
                plane.faces
            ));
        }
        let decision = OpeningWidth {
            rim: mouth.spans.clone(),
            contour: mouth.contour.clone(),
            maximum_mm: max,
            diameter_bounds_mm: [lo, hi],
        };
        self.decisions.push(decision);
        Ok((hi <= max).then(|| mouth.contour.clone()))
    }

    /// All outer trims are required to prove the whole lower face lies
    /// inside a mouth. Tessellations of two coincident circles can have
    /// unrelated chord counts, phases and deflections.
    pub fn lower(&self, face: FaceId, z: f64) -> Result<Vec<Contour2>, String> {
        let rings = self
            .source
            .as_ref()
            .ok_or("Missing source for a lower floor.")?
            .planar_wires(&BTreeSet::from([face]), self.frame, z, false)?;
        if rings.is_empty() {
            return Err(format!(
                "Cannot establish the exterior of lower floor {}.",
                face.0
            ));
        }
        Ok(rings.into_iter().map(|m| m.contour).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::Point2;
    use std::f64::consts::FRAC_PI_4;

    #[test]
    fn in_plane_rotation_and_source_sense_preserve_the_placed_rim() {
        use chipwise_geom::{Rigid, Unit3};
        let part = crate::analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/blind-hole.step"
        ))
        .unwrap();
        let source = Source::new(&part).unwrap();
        let selected = BTreeSet::from([FaceId(2)]);
        let cancel = CancellationToken::default();
        for offset in [Point3::ZERO, Point3::new(50., -23., 10.)] {
            let frame = OperationFrame {
                frame: Rigid::from_axes(offset, Unit3::Y, -Unit3::X, 1e-10).unwrap(),
                axis: Unit3::Z,
            };
            let mouths = source
                .planar_wires(&selected, frame, 12. - offset.z, true)
                .unwrap();
            let [mouth] = mouths.as_slice() else { panic!() };
            assert_eq!(mouth.measure(5., &cancel).unwrap(), [5., 5.]);
            let span = mouth.spans[0];
            let mate = source.mate(span).unwrap().unwrap();
            assert_ne!(mate.face, span.face);
            assert_eq!(source.mate(mate).unwrap(), Some(span));
            let mut all = selected.clone();
            all.insert(mate.face);
            assert!(
                source
                    .boundary(&all)
                    .unwrap()
                    .iter()
                    .flatten()
                    .all(|s| s.edge != span.edge)
            );
        }
    }

    #[test]
    fn a_rotated_slot_uses_its_short_side_and_respects_uncertainty() {
        let unit = Point2::new(chipwise_trig::cos(FRAC_PI_4), chipwise_trig::sin(FRAC_PI_4));
        let v = unit.perp();
        let points = [Point2::ZERO, unit * 12., unit * 12. + v * 4., v * 4.];
        let contour = Contour2::new(
            (0..4)
                .map(|i| Seg2::Line {
                    from: points[i],
                    to: points[(i + 1) % 4],
                })
                .collect(),
            true,
            1e-9,
        )
        .unwrap();
        let mut mouth = Mouth {
            spans: vec![],
            contour,
            circle: None,
            error: 0.,
        };
        let cancel = CancellationToken::default();
        let [lo, hi] = mouth.measure(3.99, &cancel).unwrap();
        assert!(3.99 < lo && lo <= 4. && hi >= 4.);
        let [lo, hi] = mouth.measure(4.01, &cancel).unwrap();
        assert!(lo <= 4. && hi >= 4. && hi <= 4.01);
        mouth.error = 0.01;
        let [lo, hi] = mouth.measure(4.01, &cancel).unwrap();
        assert!(lo <= 4. && hi > 4.01);
        cancel.cancel();
        assert!(mouth.measure(4.01, &cancel).is_err());
    }
}
