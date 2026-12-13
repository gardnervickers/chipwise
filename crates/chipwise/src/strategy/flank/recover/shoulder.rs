//! Locate straight through shoulders from the boundary of a selected plane.
use super::{FitError, ThroughFits, Triangle};
use chipwise_geom::{Chart, Part, Point3, PointIn, Rigid, Unit3, UnitIn};
use std::collections::{BTreeMap, BTreeSet};

/// One direction supported by a floor and a full wall. Multiple results
/// refer to different sides and can have different machining objectives.
#[derive(Debug)]
pub struct ShoulderFit {
    /// Local X along the foot, Y toward the floor shelf, Z along supplied up.
    pub frame: Rigid<Chart, Part>,
    /// Geometry in that frame. The floor is local Z zero.
    pub fits: ThroughFits,
    /// Endpoints of the supporting edge chain in part coordinates.
    pub foot: [[f64; 3]; 2],
    /// Coordinate roundoff window used at the rectangle boundary, mm.
    pub roundoff: f64,
}

type Key = [u64; 3];
fn key(p: [f64; 3]) -> Key {
    p.map(|v| if v == 0. { 0 } else { v.to_bits() })
}
fn point(k: Key) -> Point3 {
    Point3::from_array(k.map(f64::from_bits))
}

impl ThroughFits {
    /// Find through walls bordering upward faces in the given floor plane.
    /// The origin lies on the plane and supplies the chart origin. The
    /// caller selects a side when multiple shoulders meet the conditions.
    ///
    /// Require a closed, conforming, outward-oriented mesh with exactly
    /// shared edge coordinates. Broken seams, branching chains, corners,
    /// loops and partial shoulders can exclude otherwise useful directions.
    /// Empty means no supported proposal. This does not check access or
    /// assign a machine. Apply the reserves in [Self::recover] and allow
    /// separately for coordinate roundoff at the floor, top and ends.
    pub fn shoulders(
        mesh: &[[[f64; 3]; 3]],
        origin: Point3,
        up: Unit3,
        budget: f64,
    ) -> Result<Vec<ShoulderFit>, FitError> {
        if !origin.is_finite() || !budget.is_finite() || budget < 0. || mesh.is_empty() {
            return Err(FitError::Input);
        }
        let mut scale = origin.abs().max_element().max(1.);
        for &v in mesh.iter().flatten() {
            let p = Point3::from_array(v);
            if !p.is_finite() {
                return Err(FitError::Input);
            }
            scale = scale.max(p.abs().max_element());
        }
        let eps = 128. * f64::EPSILON * scale;
        // On an outward-oriented floor triangle, the interior is left
        // of the edge when viewed from above. Thus +Y points into the
        // shelf and the adjacent rising triangle runs the other way.
        let mut floor = BTreeSet::new();
        let mut rising = BTreeSet::new();
        for &tri in mesh {
            let p = tri.map(Point3::from_array);
            let z = p.map(|v| (v - origin).dot(up.get()));
            if !z.iter().all(|v| v.is_finite()) {
                return Err(FitError::Input);
            }
            let flat = z.iter().all(|v| v.abs() <= eps);
            if flat && (p[1] - p[0]).cross(p[2] - p[0]).dot(up.get()) <= 0. {
                continue;
            }
            for i in 0..3 {
                let j = (i + 1) % 3;
                if z[i].abs() > eps || z[j].abs() > eps {
                    continue;
                }
                if flat {
                    floor.insert((key(tri[i]), key(tri[j])));
                } else if z[(i + 2) % 3] > eps {
                    rising.insert((key(tri[j]), key(tri[i])));
                }
            }
        }
        let mut next = BTreeMap::new();
        let mut ends = BTreeSet::new();
        for &(a, b) in floor.intersection(&rising) {
            if next.insert(a, b).is_some() || !ends.insert(b) {
                return Err(FitError::Coverage);
            }
        }
        let mut out = Vec::new();
        for &a in next.keys().filter(|a| !ends.contains(*a)) {
            // No branching, so a path with an initial endpoint cannot
            // enter a cycle. Closed loops have no initial endpoint.
            let mut b = a;
            while let Some(&c) = next.get(&b) {
                b = c;
            }
            let d = point(b) - point(a);
            let Some(y) = Unit3::new(up.get().cross(d)) else {
                continue;
            };
            let Some(x) = Unit3::new(y.get().cross(up.get())) else {
                continue;
            };
            if d.length() <= eps {
                continue;
            }
            let mut k = a;
            let mut straight = true;
            while let Some(&c) = next.get(&k) {
                if (point(c) - point(a)).dot(y.get()).abs() > eps
                    || (point(c) - point(k)).dot(x.get()) <= eps
                {
                    straight = false;
                    break;
                }
                k = c;
            }
            if !straight {
                continue;
            }
            let frame = Rigid::<Chart, Part>::from_axes(origin, x, y, 64. * f64::EPSILON)
                .map_err(|_| FitError::Input)?;
            let foot = [point(a).to_array(), point(b).to_array()];
            if let Some(fits) = in_chart(mesh, &frame, foot, eps, budget) {
                out.push(ShoulderFit {
                    frame,
                    fits,
                    foot,
                    roundoff: eps,
                });
            }
        }
        Ok(out)
    }
}

fn in_chart(
    mesh: &[Triangle],
    frame: &Rigid<Chart, Part>,
    foot: [[f64; 3]; 2],
    eps: f64,
    budget: f64,
) -> Option<ThroughFits> {
    // Match StockView::material_extent_in, including the order of
    // arithmetic. An inverse quaternion applied to a translated point
    // can put a coincident top a few ulps below the projected stock.
    let origin = frame.apply_point(PointIn::new(Point3::ZERO)).into_inner();
    let axes = [Unit3::X, Unit3::Y, Unit3::Z].map(|u| {
        let axis = frame.apply_unit(UnitIn::new(u)).into_inner().get();
        (axis, axis.dot(origin))
    });
    let project = |p| axes.map(|(axis, offset)| axis.dot(Point3::from_array(p)) - offset);
    let [left, right] = foot.map(|p| project(p)[0]);
    if right - left <= 2. * eps {
        return None;
    }
    let mut tris = Vec::with_capacity(mesh.len());
    let mut top = 0_f64;
    for &tri in mesh {
        let mut t = tri.map(project);
        for v in &mut t {
            if v[0] < left - eps || v[0] > right + eps {
                return None;
            }
            if (v[0] - left).abs() <= eps {
                v[0] = left
            }
            if (v[0] - right).abs() <= eps {
                v[0] = right
            }
            if v[2].abs() <= eps {
                v[2] = 0.
            }
            top = top.max(v[2]);
        }
        tris.push(t);
    }
    if top <= 2. * eps {
        return None;
    }
    for v in tris.iter_mut().flatten() {
        if (v[2] - top).abs() <= eps {
            v[2] = top
        }
    }
    ThroughFits::recover(&tris, 0., budget).ok()
}
