//! Optional STEP spline evaluation for planning guides in part coordinates.
//!
//! The immutable source is reopened once on first use. Queries use Rust-owned
//! geometry and do not call the host or depend on the calling thread. Use the
//! operation's current part to look up faces after applying body selections.
//! These are numerical samples. The trim loops are polylines, and the ray
//! solver uses sampled seeds. Neither a hit nor a miss certifies clearance.

mod project;
mod trim;

pub use chipwise_geom::FaceId;
use haecceity::{
    geom::{self, Surface},
    nurbs::NurbsSurface,
    uv::UvLoop,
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
            evaluator: 3, // Evaluate the placed occurrence in document coordinates.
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
    /// Non-spline face or trim with no unambiguous supported parameter lift.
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
    trim: trim::TrimDomain,
    projection: std::sync::OnceLock<project::SeedGrid>,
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
        let source = self.chamfer_surface().ok_or(Unavailable)?;
        let part = source.geometry().map_err(|_| Unavailable)?;
        if slots.len() != part.faces.len() || part.unresolved_faces().contains(&i) {
            return Err(Unavailable);
        }
        let face = &part.faces[i];
        let Surface::Freeform { surface, .. } = &face.surface else {
            return Err(FaceError::Unsupported);
        };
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
            trim: trim::TrimDomain::new(surface, loops)?,
            projection: Default::default(),
        })
    }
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
        let trim = self.trim.classify(uv)?;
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

    /// Return one resolved crossing in (0, max_distance] mm. Distinct
    /// retained parameter roots and retained grazing are ambiguous.
    /// Numerical projection is for planning guides only.
    pub fn project(
        &self,
        origin: [f64; 3],
        direction: [f64; 3],
        max_distance: f64,
    ) -> Result<SurfaceSample, FaceError> {
        project::project(self, origin, direction, max_distance)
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
        let mut face = face(&patch, &loops);
        face.reversed = true;
        assert!(matches!(face.evaluate([0., 0.5]), Err(FaceError::Singular)));
        assert!(matches!(
            face.evaluate([0.5, 0.5]),
            Err(FaceError::OutsideTrim)
        ));
        assert_eq!(face.evaluate([0.25, 0.5]).unwrap().trim, Trim::Boundary);
        assert_eq!(face.evaluate([0.9, 0.5]).unwrap().normal, [0., 0., -1.]);
    }

    pub(super) fn face<'a>(surface: &'a NurbsSurface, loops: &[UvLoop]) -> FreeformFace<'a> {
        FreeformFace {
            key: FaceKey(SourceKey::new([0; 32], 0), FaceId(0)),
            surface,
            reversed: false,
            trim: trim::TrimDomain::new(surface, loops).unwrap(),
            projection: Default::default(),
        }
    }

    // Exact rational unit cylinder, four quarter arcs. The native parameter
    // is not the polar angle. Swapping the tensor directions exercises V seams.
    fn cylinder(swap: bool) -> NurbsSurface {
        let ring = [
            (1., 0.),
            (1., 1.),
            (0., 1.),
            (-1., 1.),
            (-1., 0.),
            (-1., -1.),
            (0., -1.),
            (1., -1.),
            (1., 0.),
        ];
        let knots = vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.];
        let line = vec![0., 0., 1., 1.];
        let row = |i: usize, j: usize| [ring[i].0, ring[i].1, j as f64];
        let weight = |i: usize| {
            if i % 2 == 0 {
                1.
            } else {
                std::f64::consts::FRAC_1_SQRT_2
            }
        };
        if swap {
            NurbsSurface::new(
                1,
                2,
                (0..2)
                    .map(|j| (0..9).map(|i| row(i, j)).collect())
                    .collect(),
                vec![(0..9).map(weight).collect(); 2],
                line,
                knots,
            )
            .unwrap()
        } else {
            NurbsSurface::new(
                2,
                1,
                (0..9).map(|i| vec![row(i, 0), row(i, 1)]).collect(),
                (0..9).map(|i| vec![weight(i); 2]).collect(),
                knots,
                line,
            )
            .unwrap()
        }
    }

    #[test]
    fn freeform_a_band_has_two_real_edges_and_no_seam_edge() {
        let cylinder = cylinder(false);
        let ring = |v| {
            let mut ring = rectangle(0., 1.);
            ring.points = (0..=8).map(|i| (i as f64 / 8., v)).collect();
            ring
        };
        let band = face(&cylinder, &[ring(0.2), ring(0.8)]);
        for u in [0., 0.125, 0.45, 0.75, 1.] {
            assert_eq!(band.evaluate([u, 0.2]).unwrap().trim, Trim::Boundary);
            assert_eq!(band.evaluate([u, 0.5]).unwrap().trim, Trim::Interior);
            assert_eq!(band.evaluate([u, 0.9]), Err(FaceError::OutsideTrim));
        }
        // Both parameter ends describe the same crossing at x=1.
        let sample = band.project([2., 0., 0.5], [-1., 0., 0.], 1.5).unwrap();
        assert_eq!(sample.trim, Trim::Interior);
        assert!(geom::dist(sample.point, [1., 0., 0.5]) < 1e-8);
        // The opposite side is a second retained crossing.
        assert_eq!(
            band.project([2., 0., 0.5], [-1., 0., 0.], 4.),
            Err(FaceError::Ambiguous)
        );
        assert!(matches!(
            trim::TrimDomain::new(&cylinder, &[ring(0.2)]),
            Err(FaceError::Unsupported)
        ));
    }

    #[test]
    fn freeform_cylinder_seam_and_hole_agree_with_an_independent_interval_test() {
        for swap in [false, true] {
            let patch = cylinder(swap);
            let uv = |u: f64, v: f64| if swap { [v, u] } else { [u, v] };
            let crossing = |width: f64, lo: f64, hi: f64| {
                let mut l = rectangle(0., 1.);
                l.points = [
                    (1. - width, lo),
                    (width, lo),
                    (width, hi),
                    (1. - width, hi),
                    (1. - width, lo),
                ]
                .map(|(u, v)| {
                    let [a, b] = uv(u, v);
                    (a, b)
                })
                .to_vec();
                l
            };
            let face = face(&patch, &[crossing(0.2, 0.1, 0.9), crossing(0.05, 0.4, 0.6)]);
            for i in 0..=100 {
                for j in 0..=20 {
                    let u = i as f64 / 100.;
                    let v = j as f64 / 20.;
                    let x = i.min(100 - i);
                    let expected = if x > 20 || !(2..=18).contains(&j) || (x < 5 && j > 8 && j < 12)
                    {
                        Err(FaceError::OutsideTrim)
                    } else if x == 20
                        || j == 2
                        || j == 18
                        || (x <= 5 && (j == 8 || j == 12))
                        || (x == 5 && (8..=12).contains(&j))
                    {
                        Ok(Trim::Boundary)
                    } else {
                        Ok(Trim::Interior)
                    };
                    let actual = face.evaluate(uv(u, v));
                    if let Ok(sample) = actual {
                        let [x, y, z] = sample.point;
                        assert!((x * x + y * y - 1.).abs() < 1e-12 && (z - v).abs() < 1e-12);
                    }
                    assert_eq!(actual.map(|s| s.trim), expected, "swap={swap}, {u}, {v}");
                }
            }
        }
    }
}
