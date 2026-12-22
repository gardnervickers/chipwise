//! Placed surface trims shared by machining objectives. A span is one
//! occurrence on one face. Its mate can be a second use on the same face
//! (a periodic seam). Neither coordinates nor display edge IDs are topology.
pub(crate) mod planar;
mod projection;
pub(crate) use projection::Projection;
mod routes;
pub(crate) use routes::cylinder_wires;
use std::collections::{BTreeMap, BTreeSet};

use chipwise_geom::FaceId;
use haecceity::brep::{Edge, Face};

use crate::{Part, PartModel, geometry_identity::FaceReference};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Span {
    pub face: FaceId,
    pub wire: usize,
    pub index: usize,
    pub edge: usize,
    /// Loop follows the edge's start to end. The curve's own increasing
    /// parameter can point either way (Edge::same_sense).
    pub forward: bool,
}

pub(crate) struct Source<'a> {
    part: &'a Part,
    edges: std::sync::OnceLock<
        std::collections::HashMap<crate::geometry_identity::ImportedEntity, Option<usize>>,
    >,
    model: &'a PartModel,
    placed: &'a haecceity::Part,
    faces: Vec<Vec<Span>>,
    incidence: Vec<Vec<Span>>,
}

impl<'a> Source<'a> {
    pub fn new(part: &'a Part) -> Result<Self, String> {
        let model = part
            .model
            .as_ref()
            .ok_or("Missing placed source geometry.")?;
        let placed = model.source.geometry().map_err(Clone::clone)?;
        let mut incidence = vec![Vec::new(); placed.edges.len()];
        let mut faces = vec![Vec::new(); placed.faces.len()];
        for (slot, face) in placed.faces.iter().enumerate() {
            for (wire, lp) in face.loops.iter().enumerate() {
                for (index, &(edge, forward)) in lp.edges.iter().enumerate() {
                    let span = Span {
                        face: FaceId(slot as u32),
                        wire,
                        index,
                        edge,
                        forward,
                    };
                    incidence
                        .get_mut(edge)
                        .ok_or("Invalid placed trim edge.")?
                        .push(span);
                    faces[slot].push(span);
                }
            }
        }
        Ok(Self {
            part,
            edges: Default::default(),
            model,
            placed,
            faces,
            incidence,
        })
    }

    pub fn face(&self, id: FaceId) -> Result<&'a Face, String> {
        let slot = id.0 as usize;
        let missing = || format!("Missing or unresolved placed trim for face {slot}.");
        let face = self.placed.faces.get(slot).ok_or_else(missing)?;
        let reference = self.model.face_reference(slot).ok_or_else(missing)?;
        if self.placed.unresolved_faces().contains(&slot)
            || matches!(reference, FaceReference::Step(entity)
                if self.placed.face_source(slot).map(Into::into) != Some(entity.topology))
        {
            return Err(missing());
        }
        Ok(face)
    }

    pub fn edge(&self, span: Span) -> &'a Edge {
        &self.placed.edges[span.edge]
    }

    pub fn uses(&self, id: FaceId) -> Result<&[Span], String> {
        let face = self.face(id)?;
        let spans = &self.faces[id.0 as usize];
        for &span in spans {
            let wire = &face.loops[span.wire].edges;
            let (next, forward) = wire[(span.index + 1) % wire.len()];
            let (a, b) = self.edge(span).vertices;
            let (c, d) = self.placed.edges[next].vertices;
            if self.placed.unresolved_edges().contains(&span.edge)
                || (if span.forward { b } else { a }) != (if forward { c } else { d })
            {
                return Err(format!(
                    "Unresolved trim on face {} at edge {}.",
                    id.0, span.edge
                ));
            }
        }
        Ok(spans)
    }

    pub fn mate(&self, span: Span) -> Result<Option<Span>, String> {
        let side = self.face(span.face)?;
        let other = match self.incidence[span.edge].as_slice() {
            [a] if *a == span => return Ok(None),
            [a, b] if *a == span => b,
            [a, b] if *b == span => a,
            _ => return Err(format!("Ambiguous incidence at edge {}.", span.edge)),
        };
        if other.forward == span.forward
            || side.solid != self.face(other.face)?.solid
            || self.placed.unresolved_edges().contains(&span.edge)
        {
            return Err(format!("Inconsistent incidence at edge {}.", span.edge));
        }
        Ok(Some(*other))
    }

    /// Cancel only shared edges within this particular use. Other uses,
    /// such as a coincident exclusion, still refer to the original spans.
    pub fn boundary(&self, selected: &BTreeSet<FaceId>) -> Result<Vec<Vec<Span>>, String> {
        let mut next = BTreeMap::new();
        for &face in selected {
            for &span in self.uses(face)? {
                if self.mate(span)?.is_some_and(|m| selected.contains(&m.face)) {
                    continue;
                }
                let (a, b) = self.edge(span).vertices;
                let (from, to) = if span.forward { (a, b) } else { (b, a) };
                if next.insert(from, (to, span)).is_some() {
                    return Err(format!("Branching selected boundary at vertex {from}."));
                }
            }
        }
        cycles(next)
    }
}

/// Join mated group boundaries and seam-interrupted import trims by
/// directed source vertices. Coordinates are never a substitute for a mate.
fn cycles<T>(mut next: BTreeMap<usize, (usize, T)>) -> Result<Vec<Vec<T>>, String> {
    let mut contours = Vec::new();
    while let Some((start, (mut end, first))) = next.pop_first() {
        let mut contour = vec![first];
        while end != start {
            let (to, span) = next
                .remove(&end)
                .ok_or_else(|| format!("Open selected boundary at vertex {end}."))?;
            contour.push(span);
            end = to;
        }
        contours.push(contour);
    }
    Ok(contours)
}
