//! Optional STEP spline evaluation for planning guides in part coordinates.
//!
//! The immutable source is reopened once on first use. Queries use Rust-owned
//! geometry and do not call the host or depend on the calling thread. Use the
//! operation's current part to look up faces after applying body selections.
//! These are numerical samples. The trim loops are polylines, and the ray
//! solver uses sampled seeds. Neither a hit nor a miss certifies clearance.

pub use chipwise_geom::FaceId;
use haecceity::{
    geom::{self, Surface},
    nurbs::NurbsSurface,
    uv::{FaceDomain, UvLoop},
};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct SourceKey {
    sha256: [u8; 32],
    product: usize,
    loader: u32,
    evaluator: u32,
}

impl SourceKey {
    pub(crate) fn new(sha256: [u8; 32], product: usize) -> Self {
        Self {
            sha256,
            product,
            loader: specify_core::part::LOADER_VERSION,
            evaluator: 1,
        }
    }
}

/// Identity for face samples only. Planning also depends on selection, setup,
/// stock, tool and strategy. The source portion participates in operation reuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FaceKey(SourceKey, FaceId);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceError {
    /// No source, invalid face, unresolved geometry or excluded body.
    Unavailable,
    /// Only open B-spline patches are supported.
    Unsupported,
    InvalidInput,
    OutsideTrim,
    /// No crossing in the requested interval on this trimmed face.
    Miss,
    /// Multiple crossings, grazing incidence or unresolved intersection.
    Ambiguous,
    /// The partials do not define a regular tangent plane.
    Singular,
}

impl std::fmt::Display for FaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "STEP face evaluation failed ({self:?})")
    }
}
impl std::error::Error for FaceError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trim {
    Interior,
    /// On the sampled UV trim, within numerical roundoff.
    Boundary,
}

/// Point in mm, partials in mm per native parameter unit and outward unit
/// normal. Reversing a face flips the normal but leaves its partials unchanged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceSample {
    pub point: [f64; 3],
    pub uv: [f64; 2],
    pub du: [f64; 3],
    pub dv: [f64; 3],
    pub normal: [f64; 3],
    pub trim: Trim,
}

#[derive(Debug)]
pub struct FreeformFace<'a> {
    key: FaceKey,
    surface: &'a NurbsSurface,
    reversed: bool,
    domain: &'a FaceDomain,
    loops: &'a [UvLoop],
}

impl crate::Part {
    /// Look up an original STEP face by its stable mesh face slot.
    pub fn freeform_face(&self, id: FaceId) -> Result<FreeformFace<'_>, FaceError> {
        use FaceError::Unavailable;
        let i = id.0 as usize;
        let slots = self.mesh["faces"].as_array().ok_or(Unavailable)?;
        if i >= slots.len() {
            return Err(Unavailable);
        }
        if let Some(kept) = self.analysis.get("machined_faces")
            && !kept
                .as_array()
                .is_some_and(|faces| faces.iter().any(|v| v.as_u64() == Some(i as u64)))
        {
            return Err(Unavailable);
        }
        let source = self.chamfer_surface.as_ref().ok_or(Unavailable)?;
        let part = source.geometry().map_err(|_| Unavailable)?;
        if slots.len() != part.faces.len() || part.unresolved_faces().contains(&i) {
            return Err(Unavailable);
        }
        let face = &part.faces[i];
        let Surface::Freeform { surface, .. } = &face.surface else {
            return Err(FaceError::Unsupported);
        };
        // A closed spline can have a trim that jumps across the parameter
        // seam. The kernel unwraps those loops for parity but exposes only
        // the raw segments. A raw segment would admit a false boundary.
        if closed(surface) {
            return Err(FaceError::Unsupported);
        }
        if face
            .loops
            .iter()
            .flat_map(|l| &l.edges)
            .any(|&(e, _)| part.unresolved_edges().contains(&e))
        {
            return Err(Unavailable);
        }
        let loops = part
            .uv_loops(i)
            .filter(|l| !l.is_empty())
            .ok_or(Unavailable)?;
        Ok(FreeformFace {
            key: FaceKey(source.source_key(), id),
            surface,
            reversed: face.reversed,
            domain: part.domain(i).ok_or(Unavailable)?,
            loops,
        })
    }
}

// Conservative subset of the STEP reader's closure probes. Coincident
// end curves at all three stations are enough to decline the patch.
fn closed(surface: &NurbsSurface) -> bool {
    let (u0, u1, v0, v1) = surface.domain();
    let (lo, hi) = surface.control_bounds();
    let tolerance = 1e-9 * geom::dist(lo, hi).max(1e-300);
    let stations = [0., 0.5, 1.];
    stations.iter().all(|&t| {
        let v = v0 + (v1 - v0) * t;
        geom::dist(surface.value(u0, v), surface.value(u1, v)) <= tolerance
    }) || stations.iter().all(|&t| {
        let u = u0 + (u1 - u0) * t;
        geom::dist(surface.value(u, v0), surface.value(u, v1)) <= tolerance
    })
}

impl FreeformFace<'_> {
    pub fn key(&self) -> FaceKey {
        self.key
    }

    /// Evaluate at native STEP parameters. Reject out-of-domain input before
    /// the spline evaluator can clamp it to the edge of its knot rectangle.
    pub fn evaluate(&self, uv: [f64; 2]) -> Result<SurfaceSample, FaceError> {
        let [u, v] = uv;
        if !u.is_finite() || !v.is_finite() {
            return Err(FaceError::InvalidInput);
        }
        let (a, b, c, d) = self.surface.domain();
        if !(a..=b).contains(&u) || !(c..=d).contains(&v) {
            return Err(FaceError::OutsideTrim);
        }
        let trim = if self.on_boundary(uv, [b - a, d - c]) {
            Trim::Boundary
        } else if self.domain.contains(u, v) {
            Trim::Interior
        } else {
            return Err(FaceError::OutsideTrim);
        };
        let (point, du, dv) = self.surface.value_and_partials(u, v);
        let cross = geom::cross(du, dv);
        if !point.iter().all(|x| x.is_finite())
            || geom::norm(cross) <= 1e-12 * geom::norm(du) * geom::norm(dv)
        {
            return Err(FaceError::Singular);
        }
        let mut normal = geom::unit(cross).ok_or(FaceError::Singular)?;
        if self.reversed {
            normal = geom::scale(normal, -1.);
        }
        Ok(SurfaceSample {
            point,
            uv,
            du,
            dv,
            normal,
            trim,
        })
    }

    // Parity alone arbitrarily assigns points on the trim to one side.
    fn on_boundary(&self, [u, v]: [f64; 2], span: [f64; 2]) -> bool {
        let local =
            |(x, y): (f64, f64)| chipwise_geom::Point2::new((x - u) / span[0], (y - v) / span[1]);
        self.loops.iter().any(|l| {
            l.points.windows(2).any(|pair| {
                let a = local(pair[0]);
                let edge = local(pair[1]) - a;
                let t = if edge.length_squared() == 0.0 {
                    0.
                } else {
                    (-a.dot(edge) / edge.length_squared()).clamp(0., 1.)
                };
                (a + t * edge).length_squared() <= 1e-20
            })
        })
    }

    /// Return one resolved crossing in (0, max_distance] mm, normalizing
    /// direction. Multiple retained hits or any grazing on the underlying
    /// spline yield Ambiguous, even for grazing outside the trim. The solver
    /// merges nearly coincident distances before trimming. Do not rely on
    /// this to distinguish overlapping branches of self-intersecting faces.
    pub fn project(
        &self,
        origin: [f64; 3],
        direction: [f64; 3],
        max_distance: f64,
    ) -> Result<SurfaceSample, FaceError> {
        if !origin.iter().all(|x| x.is_finite()) || !max_distance.is_finite() || max_distance <= 0.
        {
            return Err(FaceError::InvalidInput);
        }
        let dir = geom::unit(direction).ok_or(FaceError::InvalidInput)?;
        let (hits, grazing) = self.surface.ray_hits(origin, dir, max_distance);
        if grazing {
            return Err(FaceError::Ambiguous);
        }
        let mut answer = None;
        for (t, u, v) in hits {
            let sample = match self.evaluate([u, v]) {
                Err(FaceError::OutsideTrim) => continue,
                other => other?,
            };
            let residual = geom::dist(sample.point, geom::add(origin, geom::scale(dir, t)));
            if answer.is_some() || !residual.is_finite() || residual > 1e-7 {
                return Err(FaceError::Ambiguous);
            }
            answer = Some(sample);
        }
        answer.ok_or(FaceError::Miss)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rectangle(lo: f64, hi: f64) -> UvLoop {
        UvLoop {
            points: vec![(lo, lo), (hi, lo), (hi, hi), (lo, hi), (lo, lo)],
            anchors: vec![],
            sources: vec![],
            winds_u: false,
            winds_v: false,
        }
    }

    #[test]
    fn freeform_trim_hole_and_reversed_singular_patch() {
        let loops = [rectangle(0., 1.), rectangle(0.25, 0.75)];
        let domain = FaceDomain::new(&loops, (false, false));
        let knots = vec![0., 0., 1., 1.];
        // S(u,v)=(u,u*v,0). The edge u=0 collapses to one point.
        let patch = NurbsSurface::new(
            1,
            1,
            vec![vec![[0.; 3]; 2], vec![[1., 0., 0.], [1., 1., 0.]]],
            vec![vec![1.; 2]; 2],
            knots.clone(),
            knots,
        )
        .unwrap();
        assert!(!closed(&patch));
        let face = FreeformFace {
            key: FaceKey(SourceKey::new([0; 32], 0), FaceId(0)),
            surface: &patch,
            reversed: true,
            domain: &domain,
            loops: &loops,
        };
        assert!(matches!(face.evaluate([0., 0.5]), Err(FaceError::Singular)));
        assert!(matches!(
            face.evaluate([0.5, 0.5]),
            Err(FaceError::OutsideTrim)
        ));
        assert_eq!(face.evaluate([0.25, 0.5]).unwrap().trim, Trim::Boundary);
        assert_eq!(face.evaluate([0.9, 0.5]).unwrap().normal, [0., 0., -1.]);
    }

    #[test]
    fn freeform_detects_a_closed_parameter_before_classifying_raw_edges() {
        let row = |x| vec![[x, 0., 0.], [x, 1., 0.]];
        let patch = NurbsSurface::new(
            2,
            1,
            vec![row(0.), row(1.), row(0.)],
            vec![vec![1.; 2]; 3],
            vec![0., 0., 0., 1., 1., 1.],
            vec![0., 0., 1., 1.],
        )
        .unwrap();
        assert!(closed(&patch));
    }
}
