//! Directed authored routes. Keep the user's order and orientation even
//! when a coincident face rim runs in the opposite direction.

use chipwise_geom::{Contour2, FaceId, Point3, Seg2};
use haecceity::geom::Curve;

use super::{Projection, Source};
use crate::GeometryChain;

pub(crate) struct Route<'a>(Vec<(&'a haecceity::brep::Edge, bool)>);

/// Recover physical cycles from a cylindrical STEP wire after its
/// opposite parameter-seam uses have been removed. A port touching that
/// seam contributes *two open fragments* to the parametric outer wire.
/// Winding identifies the two rims regardless of the arbitrary cut.
pub(crate) fn cylinder_wires(
    part: &haecceity::Part,
    surface: &haecceity::geom::Surface,
    uses: impl Iterator<Item = (usize, bool)>,
) -> Option<(Vec<Vec<(usize, bool)>>, usize)> {
    use chipwise_geom::Unit3;
    let haecceity::geom::Surface::Cylinder { frame, radius } = surface else {
        return None;
    };
    let mut next = std::collections::BTreeMap::new();
    for (edge, forward) in uses {
        let (a, b) = part.edges.get(edge)?.vertices;
        let (from, to) = if forward { (a, b) } else { (b, a) };
        if next.insert(from, (to, (edge, forward))).is_some() {
            return None;
        }
    }
    let loops = super::cycles(next).ok()?;
    let chart = chipwise_ops_rotary::wrapped::WrapFrame::on_cylinder(
        Point3::from_array(frame.origin),
        Unit3::new(Point3::from_array(frame.z))?,
        *radius,
        Unit3::new(Point3::from_array(frame.x))?,
    )
    .ok()?;
    let mut rims = Vec::new();
    let mut ports = Vec::new();
    for wire in loops {
        let samples = Route(
            wire.iter()
                .map(|&(edge, f)| (&part.edges[edge], f))
                .collect(),
        )
        .bounded(Projection::new(Some(&chart), 0.01).ok()?)
        .ok()?;
        if chart.winds(&samples).ok()? {
            rims.push(wire);
        } else {
            ports.push(wire);
        }
    }
    if rims.len() != 2 {
        return None;
    }
    rims.extend(ports);
    Some((rims, 2))
}

impl<'a> Source<'a> {
    /// Follow an already oriented group boundary in its own direction.
    pub fn trace(
        &self,
        wire: &[super::Span],
        projection: Projection<'_>,
    ) -> Result<Vec<Point3>, String> {
        Route(
            wire.iter()
                .map(|&use_| (self.edge(use_), use_.forward))
                .collect(),
        )
        .bounded(projection)
    }

    fn placed_edge(&self, slot: usize) -> Result<usize, String> {
        let index = self.edges.get_or_init(|| {
            let mut slots = std::collections::HashMap::new();
            for i in 0..self.placed.edges.len() {
                if let Some(entity) = self.placed.edge_source(i) {
                    slots
                        .entry(entity.into())
                        .and_modify(|x| *x = None)
                        .or_insert(Some(i));
                }
            }
            slots
        });
        let missing = || format!("No unique placed trim for edge {slot}.");
        let entity = self.part.edge_reference(slot).ok_or_else(missing)?;
        let i = (*index.get(&entity.0.topology).ok_or_else(missing)?).ok_or_else(missing)?;
        if self.placed.unresolved_edges().contains(&i) {
            return Err(missing());
        }
        Ok(i)
    }

    fn mated_use(&self, i: usize, face: FaceId) -> Result<super::Span, String> {
        let missing = || {
            format!(
                "No unique mated trim for placed edge {i} on face {}.",
                face.0
            )
        };
        let mut uses = self.incidence[i].iter().filter(|s| s.face == face);
        let (Some(&span), None) = (uses.next(), uses.next()) else {
            return Err(missing());
        };
        self.mate(span)?.ok_or_else(missing)?;
        Ok(span)
    }

    /// Use the owning loop's sense, independent of the user's traversal.
    /// The mate on the adjacent face runs in the opposite direction.
    pub fn rim_span(&self, slot: usize, owner: FaceId) -> Result<super::Span, String> {
        self.uses(owner)?;
        self.mated_use(self.placed_edge(slot)?, owner)
    }

    /// A rim proof requires each picked edge to have a mate and occur once
    /// on that face. A guide or independent boundary has no such owner.
    pub fn route(&self, chain: &GeometryChain, owner: Option<FaceId>) -> Result<Route<'a>, String> {
        let mut steps = self
            .part
            .chain_steps(chain)
            .ok_or("Could not bind the directed STEP route.")?;
        if chain.reversed {
            steps.reverse();
        }
        if let Some(face) = owner {
            self.uses(face)?;
        }
        let mut edges = Vec::new();
        let mut start = None;
        let mut last = None;
        for (slot, sense) in steps {
            let i = self.placed_edge(slot)?;
            if let Some(face) = owner {
                self.mated_use(i, face)?;
            }
            let edge = &self.placed.edges[i];
            let forward = sense != chain.reversed;
            let (a, b) = edge.vertices;
            let (a, b) = if forward { (a, b) } else { (b, a) };
            if last.is_some_and(|p| p != a) {
                return Err(format!("No unique placed trim for edge {slot}."));
            }
            start.get_or_insert(a);
            last = Some(b);
            edges.push((edge, forward));
        }
        if edges.is_empty() || (start == last) != chain.closed {
            return Err("Placed edge incidence disagrees with the selected route.".into());
        }
        Ok(Route(edges))
    }
}

impl Route<'_> {
    pub fn straight_edge(&self) -> Result<[Point3; 2], String> {
        let [(edge, _)] = self.0.as_slice() else {
            return Err("Select one straight edge.".into());
        };
        super::projection::straight(edge)
    }

    /// Importer's unthinned samples in source direction. These are drive
    /// samples only, never authority for analytic width or clearance.
    pub fn samples(&self) -> Result<Vec<Point3>, String> {
        let mut points = Vec::new();
        for &(edge, forward) in &self.0 {
            if edge.samples.len() < 2 {
                return Err("Missing source trim samples.".into());
            }
            let (a, b) = if forward {
                (edge.start, edge.end)
            } else {
                (edge.end, edge.start)
            };
            if points.is_empty() {
                points.push(Point3::from_array(a));
            } else if points.last() != Some(&Point3::from_array(a)) {
                return Err("The placed chain is discontinuous.".into());
            }
            let middle = edge.samples[1..edge.samples.len() - 1]
                .iter()
                .copied()
                .map(Point3::from_array);
            if forward {
                points.extend(middle);
            } else {
                points.extend(middle.rev());
            }
            points.push(Point3::from_array(b));
        }
        Ok(points)
    }

    pub fn bounded(&self, projection: Projection<'_>) -> Result<Vec<Point3>, String> {
        let mut points = Vec::new();
        for &(edge, forward) in &self.0 {
            projection.append(edge, forward, &mut points)?;
        }
        Ok(points)
    }

    pub fn directions(
        &self,
        map: &impl Fn([f64; 3]) -> [f64; 3],
    ) -> Result<[chipwise_geom::Point2; 2], String> {
        let project = |p| Point3::from_array(map(p)).truncate();
        let xy = |v: Point3| {
            (project(v.to_array()) - project([0.; 3]))
                .try_normalize()
                .ok_or("The stock return has no projected tangent.")
        };
        let &(first, f) = self.0.first().ok_or("Empty route.")?;
        let &(last, g) = self.0.last().ok_or("Empty route.")?;
        Ok([
            xy(super::projection::outward(first, f)?)?,
            xy(super::projection::outward(last, !g)?)?,
        ])
    }

    /// Keep normal circles even in a mixed chain. Only oblique and
    /// spline segments require a tolerance-bounded approximation here.
    pub fn planar(
        &self,
        map: &impl Fn([f64; 3]) -> [f64; 3],
        projection: Projection<'_>,
    ) -> Result<Contour2, String> {
        let local = |p| Point3::from_array(map(p));
        let mut segs = Vec::new();
        for &(edge, forward) in &self.0 {
            let (a, b) = if forward {
                (edge.start, edge.end)
            } else {
                (edge.end, edge.start)
            };
            let from = local(a).truncate();
            let to = local(b).truncate();
            if let Curve::Circle { frame, radius } = &edge.curve {
                let origin = local(frame.origin);
                let axis = local(frame.to_world([0., 0., 1.])) - origin;
                if axis.truncate().length() <= 1e-10 {
                    let center = origin.truncate();
                    if (from == to && !edge.is_closed())
                        || [from, to]
                            .iter()
                            .any(|p| (p.distance(center) - radius).abs() > projection.mm)
                    {
                        return Err("Unresolved projected arc.".into());
                    }
                    segs.push(Seg2::Arc {
                        from,
                        to,
                        center,
                        ccw: (forward == edge.same_sense) == (axis.z > 0.),
                    });
                    continue;
                }
            }
            let mut path = Vec::new();
            projection.append(edge, forward, &mut path)?;
            for pair in path.windows(2) {
                let from = local(pair[0].to_array()).truncate();
                let to = local(pair[1].to_array()).truncate();
                if from != to {
                    segs.push(Seg2::Line { from, to });
                }
            }
        }
        Contour2::new(segs, true, 1e-6).map_err(|e| e.to_string())
    }
}
