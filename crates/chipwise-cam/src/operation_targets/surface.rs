//! Axial extent of a surface selection in the operation frame.
//! The tool is resolved after geometry, so keep the facets which can
//! determine the lowest tip for some nonnegative corner radius.

use chipwise_geom::Vec3;
use serde_json::{Value, json};

const SUPPORT: &str = "surface_tip_support";
const UPRIGHT: f64 = 1e-6;

pub(super) struct SurfaceExtent {
    pub low: f64,
    pub high: f64,
    // Height above the bottom of the selection and tip drop per mm
    // of nose radius. Both values must come from the same facet.
    support: Vec<[f64; 2]>,
}

impl SurfaceExtent {
    pub fn of(triangles: &[[[f64; 3]; 3]]) -> Option<Self> {
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        let mut support = Vec::new();
        for triangle in triangles {
            let [a, b, c] = triangle.map(Vec3::from_array);
            let Some(normal) = (b - a).cross(c - a).try_normalize() else {
                continue;
            };
            if normal.z < -UPRIGHT {
                continue;
            }
            let height = a.z.min(b.z).min(c.z);
            low = low.min(height);
            high = high.max(a.z.max(b.z).max(c.z));
            // An upright wall drives the side of the tool. Its foot is
            // the default last level. Side contact cannot justify rolling
            // over its lower edge. An upward face drives the rounded nose.
            if normal.z > UPRIGHT && normal.z < 1. {
                support.push([height, 1. - normal.z]);
            }
        }
        if low > high {
            return None;
        }

        // A lower facet with at least as much drop wins for every tool.
        // Collapse repeated samples of a plane before saving the selection.
        support.sort_unstable_by(|[z, d], [y, e]| z.total_cmp(y).then(e.total_cmp(d)));
        let mut greatest = 0.;
        support.retain_mut(|[z, drop]| {
            *z -= low;
            if *drop <= greatest {
                return false;
            }
            greatest = *drop;
            true
        });
        Some(Self { low, high, support })
    }

    pub fn record(&self, target: &mut Value) {
        target[SUPPORT] = json!(self.support);
    }
}

/// The nominal contact limit already includes the mesh reserve. A
/// nonnegative normal allowance can only raise the tip on upward faces.
/// Explicit height and workholding limits are applied after this default.
pub(crate) fn tip_floor(target: &Value, nose: f64) -> Option<f64> {
    let support = target[SUPPORT].as_array();
    let floor = target["selected_floor_z"]
        .as_f64()
        .or_else(|| support.and_then(|_| target["floor_z"].as_f64()))?;
    let mut limit = floor;
    for plane in support.into_iter().flatten() {
        limit = limit.min(floor + plane[0].as_f64()? - nose * plane[1].as_f64()?);
    }
    Some(limit)
}

pub(crate) fn clear_support(target: &mut serde_json::Map<String, Value>) {
    target.remove(SUPPORT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_slope_only_extends_its_own_contact_height() {
        // A level ledge at zero, a higher 3:4:5 face, and an upright
        // side. A small nose reaches deepest on the ledge. A large one
        // reaches deepest on the slope. The wall never drives the tip.
        let ledge = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        let slope = [[0., 0., 0.5], [4., 0., 3.5], [0., 1., 0.5]];
        let wall = [[0., 0., 0.], [0., 0., 4.], [0., 1., 0.]];
        let upper = slope.map(|[x, y, z]| [x, y, z + 1.]);
        for faces in [[ledge, upper, slope, wall], [wall, slope, ledge, upper]] {
            let extent = SurfaceExtent::of(&faces).unwrap();
            assert_eq!(extent.support.len(), 1);
            let mut target = json!({"selected_floor_z":extent.low - 0.01});
            extent.record(&mut target);
            assert_eq!(tip_floor(&target, 1.), Some(-0.01));
            assert!((tip_floor(&target, 4.).unwrap() + 0.31).abs() < 1e-9);
        }
    }
}
