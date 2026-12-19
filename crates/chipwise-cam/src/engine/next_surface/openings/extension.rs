//! Continue the *untrimmed* STEP supports through a non-planar rim.
//! The local chart is normal to the rim, independent of the spindle and
//! of any periodic parameter seam. Keep the already meshed rim fixed.
use crate::{Part, intent::SurfacePatch};
use chipwise_geom::{
    FaceId, Point2, Point3, mesh::opening::OpeningRim, plane2d::triangulate_with_interior,
};
use haecceity::brep::Face;
use std::collections::{BTreeMap, BTreeSet};

mod seams;

const UNKNOWN: &str = "The surrounding STEP surfaces could not be continued through this opening.";
const AMBIGUOUS: &str = "The surrounding surfaces do not define a single continuous cap.";
const UNRESOLVED: &str = "The opening could not be meshed to the requested accuracy.";
const MAX_SITES: usize = 131_072;

/// Intersect one chart-normal line with the original support. Each step
/// intersects its tangent plane. Check the complete 3D residual too: an
/// inversion clamped at a spline boundary isn't a surface continuation.
fn lift(face: &Face, mut point: Point3, axis: Point3) -> Option<Point3> {
    let s = &face.surface;
    let mut hint = None;
    for _ in 0..16 {
        let (u, v) = s.parameters(point.to_array(), hint)?;
        let surface = Point3::from_array(s.value(u, v));
        let delta = surface - point;
        let mut n = Point3::from_array(s.normal(u, v)?);
        if face.reversed {
            n = -n;
        }
        if n.dot(axis) <= 1e-8 {
            return None;
        }
        if delta.length() <= 1e-8 {
            return Some(point);
        }
        point += axis * (n.dot(delta) / n.dot(axis));
        if !point.is_finite() {
            return None;
        }
        hint = Some((u, v));
    }
    None
}

struct Field<'a> {
    supports: Vec<(FaceId, &'a Face)>,
    axis: Point3,
    upper: bool,
}

impl<'a> Field<'a> {
    fn new(
        supports: Vec<(FaceId, &'a Face)>,
        rim: &OpeningRim,
        tolerance: f64,
    ) -> Result<Self, String> {
        let axis = rim.normal.get();
        // A ridge continues on the lower envelope of its supports, a
        // valley on the upper. Split copies of the same face satisfy
        // both. Do not invent a crease when neither fits the whole rim.
        let mut lower = true;
        let mut upper = true;
        for (&p, owner) in rim.vertices.iter().zip(&rim.owners) {
            for (id, face) in &supports {
                let q = lift(face, p, axis).ok_or(UNKNOWN)?;
                let d = (q - p).dot(axis);
                if owner == id && d.abs() > tolerance {
                    return Err(UNKNOWN.into());
                }
                lower &= d >= -tolerance;
                upper &= d <= tolerance;
            }
        }
        if !lower && !upper {
            return Err(AMBIGUOUS.into());
        }
        Ok(Self {
            supports,
            axis,
            upper: !lower,
        })
    }

    fn evaluate(&self, p: Point3) -> Result<(Point3, FaceId), String> {
        let mut best: Option<(Point3, FaceId)> = None;
        for &(id, face) in &self.supports {
            let q = lift(face, p, self.axis).ok_or(UNKNOWN)?;
            if best.is_none_or(|(prev, _)| {
                let d = (q - prev).dot(self.axis);
                if self.upper { d > 0. } else { d < 0. }
            }) {
                best = Some((q, id));
            }
        }
        best.ok_or_else(|| UNKNOWN.into())
    }
}

pub(super) fn extend(
    part: &Part,
    rim: OpeningRim,
    faces: Vec<FaceId>,
    chart: Vec<Point2>,
    tolerance: f64,
    stopped: &dyn Fn() -> bool,
) -> Result<SurfacePatch, String> {
    let deflection = part.mesh["deflection_mm"].as_f64().unwrap_or(tolerance);
    let chord = tolerance.min(deflection);
    if !chord.is_finite() || chord <= 0. {
        return Err(UNRESOLVED.into());
    }
    let source = part
        .chamfer_surface()
        .ok_or(UNKNOWN)?
        .geometry()
        .map_err(|_| UNKNOWN)?;
    if part.mesh["faces"].as_array().map(Vec::len) != Some(source.faces.len()) {
        return Err(UNKNOWN.into());
    }
    let mut supports = Vec::new();
    for &id in &faces {
        let i = id.0 as usize;
        let face = source.faces.get(i).ok_or(UNKNOWN)?;
        if source.unresolved_faces().contains(&i) {
            return Err(UNKNOWN.into());
        }
        supports.push((id, face));
    }

    let by_face = supports.into_iter().collect();
    mesh_supports(&by_face, rim, chart, chord, deflection, stopped)
}

fn mesh_supports(
    by_face: &BTreeMap<FaceId, &Face>,
    rim: OpeningRim,
    chart: Vec<Point2>,
    chord: f64,
    deflection: f64,
    stopped: &dyn Fn() -> bool,
) -> Result<SurfacePatch, String> {
    let faces = by_face.keys().copied().collect();
    let zones = seams::partition(&rim, &chart, by_face, chord, stopped)?;
    let mut patch = SurfacePatch {
        faces,
        vertices: rim.vertices.clone(),
        triangles: Vec::new(),
        face_of: Vec::new(),
    };
    for zone in zones {
        let local = zone.indices.iter().map(|&i| chart[i]).collect();
        let boundary = OpeningRim {
            vertices: zone.indices.iter().map(|&i| rim.vertices[i]).collect(),
            normal: rim.normal,
            owners: zone.owners,
            planar: false,
        };
        let ids: BTreeSet<_> = boundary.owners.iter().copied().collect();
        let field = Field::new(
            ids.iter().map(|id| (*id, by_face[id])).collect(),
            &boundary,
            chord,
        )?;
        let (points, triangles, face_of) =
            triangulate(&field, boundary.vertices, local, chord, deflection, stopped)?;
        let n = zone.indices.len();
        let base = patch.vertices.len();
        if base + points.len() - n > MAX_SITES {
            return Err(UNRESOLVED.into());
        }
        patch.vertices.extend_from_slice(&points[n..]);
        patch.triangles.extend(triangles.into_iter().map(|t| {
            t.map(|i| {
                let i = i as usize;
                if i < n {
                    zone.indices[i] as u32
                } else {
                    (base + i - n) as u32
                }
            })
        }));
        patch.face_of.extend(face_of);
    }
    Ok(patch)
}

type Triangulation = (Vec<Point3>, Vec<[u32; 3]>, Vec<FaceId>);

fn triangulate(
    field: &Field<'_>,
    mut vertices: Vec<Point3>,
    mut chart: Vec<Point2>,
    mut chord: f64,
    deflection: f64,
    stopped: &dyn Fn() -> bool,
) -> Result<Triangulation, String> {
    let n = vertices.len();
    // Chords shared with the input mesh cannot be moved or subdivided
    // here. Require agreement within the source mesher's own deflection.
    for i in 0..n {
        let p = (vertices[i] + vertices[(i + 1) % n]) * 0.5;
        let sag = field.evaluate(p)?.0.distance(p);
        if sag > deflection + 1e-8 {
            return Err(UNRESOLVED.into());
        }
        chord = chord.max(sag + 1e-8);
    }
    for _ in 0..24 {
        if stopped() {
            return Err(crate::PLAN_CANCELED.into());
        }
        if vertices.len() > MAX_SITES {
            return Err(UNRESOLVED.into());
        }
        let triangles = triangulate_with_interior(&chart, n).map_err(|e| e.to_string())?;
        let mut added = BTreeSet::new();
        let mut face_of = Vec::with_capacity(triangles.len());
        let before = vertices.len();
        for triangle in &triangles {
            if stopped() {
                return Err(crate::PLAN_CANCELED.into());
            }
            let [a, b, c] = triangle.map(|i| i as usize);
            let mut split = false;
            for (i, j) in [(a, b), (b, c), (c, a)] {
                let key = (i.min(j), i.max(j));
                if key.1 < n && (key.1 - key.0 == 1 || key == (0, n - 1)) {
                    continue;
                }
                if added.contains(&key) {
                    split = true;
                    continue;
                }
                let p = (vertices[i] + vertices[j]) * 0.5;
                let q = field.evaluate(p)?.0;
                if p.distance(q) > chord {
                    added.insert(key);
                    chart.push((chart[i] + chart[j]) * 0.5);
                    vertices.push(q);
                    split = true;
                }
            }
            if !split {
                let p = (vertices[a] + vertices[b] + vertices[c]) / 3.;
                let (q, id) = field.evaluate(p)?;
                if p.distance(q) > chord {
                    chart.push((chart[a] + chart[b] + chart[c]) / 3.);
                    vertices.push(q);
                }
                face_of.push(id);
            }
        }
        if vertices.len() == before {
            return Ok((vertices, triangles, face_of));
        }
    }
    Err(UNRESOLVED.into())
}

#[cfg(test)]
mod tests;
