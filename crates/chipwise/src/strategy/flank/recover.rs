//! Recover complete +Y walls in a caller-supplied chart.
use super::RuledWall;
use std::collections::BTreeMap;
mod bounds;
mod extrude;
mod radial;
pub use radial::RevolvedFit;
#[cfg(test)]
mod radial_tests;
mod shoulder;
pub use shoulder::ShoulderFit;
#[cfg(test)]
mod shoulder_tests;
type Triangle = [[f64; 3]; 3];

/// Geometry proposals for the same wall. A planar draft can admit both.
/// An absent fit is inconclusive. Neither fit is a clearance or reach check.
#[derive(Debug)]
pub struct ThroughFits {
    /// Complete X span of the part in chart coordinates.
    pub span: [f64; 2],
    /// Nonincreasing section repeated along the span, if available.
    pub extruded: Option<ExtrudedFit>,
    /// Variable draft above a straight foot, if available.
    pub ruled: Option<RuledFit>,
}

/// A wall fitted by a constant section along the traversal.
#[derive(Debug)]
pub struct ExtrudedFit {
    /// Chart (Z,Y) from the floor upwards.
    pub profile: Vec<(f64, f64)>,
    /// Peak absolute horizontal discrepancy from the input mesh in mm.
    pub deviation: f64,
}

/// Why the mesh could not supply a complete wall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitError {
    /// Nonfinite input, empty span, or invalid reserve.
    Input,
    /// The requested floor cuts across a projected facet.
    Floor,
    /// The wall cannot be established as a single complete sheet.
    Coverage,
    /// No supported profile was established within the reserve.
    Unsupported,
}
impl std::fmt::Display for FitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Input => "Invalid wall mesh, floor or fitting reserve",
            Self::Floor => "Wall crosses the requested floor",
            Self::Coverage => "Wall projection is not one complete sheet",
            Self::Unsupported => "No wall fit established within the reserve",
        })
    }
}
impl std::error::Error for FitError {}

/// A wall fitted by piecewise linear draft along the traversal.
#[derive(Debug)]
pub struct RuledFit {
    /// Chart (Z,Y) of the foot.
    pub foot: (f64, f64),
    /// Top chart Z in mm.
    pub top: f64,
    /// Increasing chart X and inward draft.
    pub stations: Vec<(f64, f64)>,
    /// Peak absolute horizontal discrepancy from the mesh in mm.
    pub deviation: f64,
}

impl RuledFit {
    /// Borrow the geometry for a ruled proposal.
    pub fn wall(&self) -> RuledWall<'_> {
        RuledWall {
            foot: self.foot,
            top: self.top,
            stations: &self.stations,
        }
    }
}

impl ThroughFits {
    /// Try two representations of a full wall in a conforming, outward
    /// oriented closed mesh. Supply all part triangles in the operation
    /// chart, with +X along travel, +Y outward and +Z up from a floor
    /// following mesh edges. Reject breaks and unmatched projected seams.
    ///
    /// Reserve `budget` mm of horizontal stock on both sides of the allowed
    /// band before planning. Include separate margins for floating point
    /// roundoff, CAD tessellation, motion resolution and posting. The fit
    /// refers to triangles only. It cannot prove the mesh is valid.
    /// The host still checks stock extent, open ends, tool and scene.
    pub fn recover(mesh: &[[[f64; 3]; 3]], floor: f64, budget: f64) -> Result<Self, FitError> {
        if !floor.is_finite()
            || !budget.is_finite()
            || budget < 0.
            || mesh.is_empty()
            || mesh.iter().flatten().flatten().any(|x| !x.is_finite())
        {
            return Err(FitError::Input);
        }
        let mut left = f64::INFINITY;
        let mut right = f64::NEG_INFINITY;
        let mut top = floor;
        for &[x, _, z] in mesh.iter().flatten() {
            left = left.min(x);
            right = right.max(x);
            top = top.max(z);
        }
        if left >= right || top <= floor {
            return Err(FitError::Input);
        }
        let mut wall = Vec::new();
        let mut upper = Vec::new();
        let mut foot = f64::NEG_INFINITY;
        let mut area = 0.;
        let mut edges = BTreeMap::new();
        for &[a, b, c] in mesh {
            let pts = [a, b, c];
            if pts.iter().all(|p| p[2] <= floor) {
                continue;
            }
            let twice = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]);
            if !twice.is_finite() {
                return Err(FitError::Input);
            }
            if twice <= 0. {
                continue;
            }
            if pts.iter().any(|p| p[2] < floor) {
                return Err(FitError::Floor);
            }
            area += 0.5 * twice;
            wall.push(pts);
            for [x, y, z] in pts {
                if z == floor {
                    foot = foot.max(y)
                }
                if z == top {
                    upper.push((x, y))
                }
            }
            // Internal projected edges must cancel with reversed orientation.
            // Only edges on the four sides may remain. Thus the winding number
            // is constant inside the rectangle. Area distinguishes one sheet
            // from multiple superposed sheets.
            for (p, q) in [(a, b), (b, c), (c, a)] {
                if (p[0] == q[0] && (p[0] == left || p[0] == right))
                    || (p[2] == q[2] && (p[2] == floor || p[2] == top))
                {
                    continue;
                }
                let key = |v: [f64; 3]| [v[0], v[2]].map(|x| if x == 0. { 0 } else { x.to_bits() });
                let (i, j) = (key(p), key(q));
                *edges.entry((i.min(j), i.max(j))).or_insert(0i64) += if i < j { 1 } else { -1 };
            }
        }
        let ratio = area / ((right - left) * (top - floor));
        if !foot.is_finite()
            || !(0.999999..=1.000001).contains(&ratio)
            || edges.values().any(|&v| v != 0)
        {
            return Err(FitError::Coverage);
        }

        let extruded = extrude::fit(&wall, budget)
            .filter(|(p, d)| super::validate(p).is_ok() && *d <= budget)
            .map(|(profile, deviation)| ExtrudedFit { profile, deviation });
        let ruled = fit_draft(wall, upper, [left, right], (floor, foot), top, budget);
        if extruded.is_none() && ruled.is_none() {
            return Err(FitError::Unsupported);
        }
        Ok(Self {
            span: [left, right],
            extruded,
            ruled,
        })
    }
}

fn fit_draft(
    wall: Vec<Triangle>,
    mut upper: Vec<(f64, f64)>,
    [left, right]: [f64; 2],
    (floor, foot): (f64, f64),
    top: f64,
    budget: f64,
) -> Option<RuledFit> {
    upper.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1)));
    upper.dedup_by(|a, b| a.0 == b.0);
    if upper.first().map(|p| p.0) != Some(left) || upper.last().map(|p| p.0) != Some(right) {
        return None;
    }
    let mut stations: Vec<(f64, f64)> = Vec::new();
    for (x, y) in upper {
        if y > foot {
            return None;
        }
        let q = (foot - y) / (top - floor);
        // Suppress redundant tessellation knots. The independent whole
        // triangle check below also bounds any error from simplification.
        while let [.., (u, a), (v, b)] = stations.as_slice() {
            if ((b - a) - (q - a) * (v - u) / (x - u)).abs() * (top - floor) > 1e-8 {
                break;
            }
            stations.pop();
        }
        stations.push((x, q));
    }
    let mut strip = RuledFit {
        foot: (floor, foot),
        top,
        stations,
        deviation: 0.,
    };
    // Bound the edge/station intersection workload on a dense mesh.
    if wall.len().saturating_mul(strip.stations.len()) > 8_000_000 {
        return None;
    }
    for tri in wall {
        let [lo, hi] = bounds::bounds(tri, strip.wall())?;
        strip.deviation = strip.deviation.max(lo.abs()).max(hi.abs());
        if strip.deviation > budget {
            return None;
        }
    }
    Some(strip)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_twist_can_fit_more_than_one_model() {
        // Width changes by 1/8 mm at the top across the strip. Neither
        // endpoint profile alone fits a 1/16 mm budget. Their mean does.
        let a = [-3., 4., 0.];
        let b = [-3., 3., 2.];
        let c = [5., 3.125, 2.];
        let d = [5., 4., 0.];
        let mesh = [[a, b, c], [a, c, d]];
        let tight = ThroughFits::recover(&mesh, 0., 0.0625_f64.next_down()).unwrap();
        assert!(tight.extruded.is_none());
        assert_eq!(tight.ruled.unwrap().deviation, 0.03125);
        let both = ThroughFits::recover(&mesh, 0., 0.0625).unwrap();
        assert!(both.ruled.is_some());
        let ext = both.extruded.unwrap();
        assert_eq!(ext.profile.last(), Some(&(2., 3.0625)));
        assert_eq!(ext.deviation, 0.0625);
        assert_eq!(
            ThroughFits::recover(&mesh, 0., 0.03125_f64.next_down()).unwrap_err(),
            FitError::Unsupported
        );
    }

    #[test]
    fn projection_requires_a_single_cover_even_at_equal_area() {
        let a = [1., 7., 3.];
        let b = [1., 7., 5.];
        let c = [4., 7., 5.];
        let d = [4., 7., 3.];
        let one = [a, b, c];
        let two = [a, c, d];
        let fits = ThroughFits::recover(&[one, two], 3., 0.).unwrap();
        assert!(fits.extruded.is_some());
        let sheet = fits.ruled.unwrap();
        assert_eq!(sheet.stations, [(1., 0.), (4., 0.)]);
        assert_eq!(sheet.foot, (3., 7.));
        // Repeated triangle and missing triangle cancel in an area check.
        for bad in [
            vec![one, one],
            vec![one, two, one, two],
            vec![one],
            vec![one, [a, d, c]],
        ] {
            assert!(ThroughFits::recover(&bad, 3., 0.01).is_err());
        }
        assert!(ThroughFits::recover(&[one, two], 4., 0.01).is_err());
        assert!(ThroughFits::recover(&[one, two], 3., f64::NAN).is_err());
        let mut leaning = [one, two];
        for [_, y, z] in leaning.iter_mut().flatten() {
            if *z == 5. {
                *y += 0.1
            }
        }
        assert!(ThroughFits::recover(&leaning, 3., 0.01).is_err());
    }
}
