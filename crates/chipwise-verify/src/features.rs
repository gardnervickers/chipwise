//! Features of the part the job did not machine, as findings.
//!
//! Stock left on a face is not judged (Gardner, 2026-12-10): an allowance,
//! a scallop or a corner round may be meant, and the stock view shows them.
//! A feature no cutter reached is another thing: a counterbore never cut, a
//! slot left solid, a chamfer on one side only, a floor a stepdown stopped
//! short of. Each face is looked at a feature's own depth off its surface,
//! where an allowance or a corner round does not reach but uncut material
//! does. This reads the stock alone: which toolpaths the job has plays no
//! part.

use std::collections::BTreeMap;

use chipwise_dexel::part::SurfaceSample;
use chipwise_finding::{Body, Class, Finding, Point, Severity, code};
use chipwise_sim::verdict::Simulation;

use crate::{Context, at};

fn dot(a: Point, b: Point) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

/// A feature of the part to look for, in the stock's frame.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct PartFeature {
    /// Its identity across replays, such as `holes:13.31`.
    pub id: String,
    /// What it is, such as `Counterbore` or `Chamfer`.
    pub name: String,
    /// Its faces, by their number in the part's mesh.
    pub faces: Vec<usize>,
    /// How far off its faces material still standing means the feature
    /// was not cut, in mm: past any allowance on it, inside the feature.
    pub depth: f64,
    /// The share of the points looked at on a face where stock standing
    /// marks it not machined.
    pub share: f64,
}

/// Surface points looked at about this far apart, in mm.
const SPACING_MM: f64 = 1.0;
/// A face is judged on at least this many points it can be looked at from.
const MIN_POINTS: usize = 4;
/// And at most this many, spread over it: a large floor at the spacing
/// would take thousands of nearest-surface queries to say the same.
const MAX_POINTS: usize = 256;

/// One warning for each feature with a face not machined
/// ([code::FEATURE_NOT_CUT]): at at least its `share` of the points looked
/// at, `depth` off the face along its outward normal, the final stock still
/// stands. A point counts only where the face is the part's nearest there,
/// so a narrow gap, an inside corner or the far wall of a slot does not.
/// A point is looked at only where `reachable` says a setup of the job can
/// cut there, given the probe point and the face's outward normal: a face
/// looking away from every setup, or the part's side below where the vise
/// lets a cutter go, is left for another setup, not forgotten.
pub fn features_not_cut(
    stock: &Simulation,
    context: &Context<'_>,
    features: &[PartFeature],
    reachable: &(dyn Fn(Point, Point) -> bool + Sync),
) -> Vec<Finding> {
    let Some(part) = stock.part() else {
        return Vec::new();
    };
    let mut faces = BTreeMap::<usize, Vec<SurfaceSample>>::new();
    for sample in part.surface_samples(SPACING_MM) {
        faces.entry(sample.face).or_default().push(sample);
    }
    features
        .iter()
        .filter_map(|feature| {
            let uncut = feature.faces.iter().find_map(|face| {
                let samples = faces.get(face).map_or(&[][..], Vec::as_slice);
                let stride = samples.len().div_ceil(MAX_POINTS).max(1);
                let points = samples.iter().step_by(stride);
                let (left, looked) = judged(stock, points, feature.depth, reachable);
                (looked.len() >= MIN_POINTS
                    && left.len() as f64 >= feature.share * looked.len() as f64)
                    .then(|| (*face, left[left.len() / 2]))
            })?;
            let (face, point) = uncut;
            Some(Finding {
                at: at(point),
                face: Some(face),
                body: Some(Body::Stock),
                detail: Some(feature.name.clone()),
                limit: Some(feature.depth),
                fingerprint: Some(format!("feature:{}", feature.id)),
                ..context.finding(code::FEATURE_NOT_CUT, Class::Skipped, Severity::Warning)
            })
        })
        .collect()
}

/// The probe points where stock stands, and every point looked at.
fn judged<'a>(
    stock: &Simulation,
    samples: impl Iterator<Item = &'a SurfaceSample>,
    depth: f64,
    reachable: &(dyn Fn(Point, Point) -> bool + Sync),
) -> (Vec<Point>, Vec<Point>) {
    let mut left = Vec::new();
    let mut looked = Vec::new();
    for sample in samples {
        let probe: Point = std::array::from_fn(|i| sample.point[i] + depth * sample.normal[i]);
        if !reachable(probe, sample.normal) {
            continue;
        }
        let Some(hit) = stock.nearest_part_surface(probe) else {
            continue;
        };
        // Off this face, outside the part, and no nearer another face.
        let outside: Point = std::array::from_fn(|i| probe[i] - hit.point[i]);
        if hit.face != sample.face || hit.distance < 0.9 * depth || dot(outside, hit.normal) <= 0.0
        {
            continue;
        }
        looked.push(probe);
        if stock.contains(probe, f64::INFINITY) {
            left.push(probe);
        }
    }
    (left, looked)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chipwise_dexel::{
        part::PartMesh,
        stock::{PoseMove, Settings, StockShape},
        tool::{Tool, ToolKind},
    };
    use chipwise_kinematics::Pose;
    use chipwise_sim::verdict::simulate_poses;

    use super::*;

    const UP: Point = [0.0, 0.0, 1.0];

    /// An axis-aligned box as a closed mesh wound outward, one face number
    /// per side: 0 -Z, 1 +Z, 2 -Y, 3 +Y, 4 -X, 5 +X.
    fn cuboid(min: Point, max: Point) -> (Vec<Point>, Vec<[u32; 3]>, Vec<usize>) {
        let corner = |i: usize| -> Point {
            [
                if i & 1 == 0 { min[0] } else { max[0] },
                if i & 2 == 0 { min[1] } else { max[1] },
                if i & 4 == 0 { min[2] } else { max[2] },
            ]
        };
        let positions = (0..8).map(corner).collect();
        // Each side's corners counterclockwise seen from outside.
        let sides: [[u32; 4]; 6] = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let mut triangles = Vec::new();
        let mut faces = Vec::new();
        for (face, [a, b, c, d]) in sides.into_iter().enumerate() {
            triangles.extend([[a, b, c], [a, c, d]]);
            faces.extend([face, face]);
        }
        (positions, triangles, faces)
    }

    fn cutter(diameter: f64) -> BTreeMap<u32, Tool> {
        BTreeMap::from([(
            1,
            Tool {
                id: "T1".into(),
                number: 1,
                kind: ToolKind::Flat,
                diameter,
                corner_radius: 0.0,
                flute_length: 20.0,
                stickout: 30.0,
                gauge_length: None,
                shank_diameter: diameter,
                holder: vec![],
                tip_angle: 118.0,
                tip_diameter: 0.0,
                neck_diameter: None,
                neck_length: None,
                revolved: None,
            },
        )])
    }

    fn feed(index: usize, from: Point, to: Point) -> PoseMove {
        PoseMove {
            from: Pose {
                axis: UP,
                tip: from,
            },
            to: Pose { axis: UP, tip: to },
            rapid: false,
            tool: Some(1),
            op: Some(0),
            line: 10,
            t0: index as f64,
            t1: index as f64 + 1.0,
        }
    }

    /// A 20 x 20 x 10 blank over a 20 x 20 x 6 part: its top face is a
    /// floor 4 mm under the blank's top. `passes` are the heights a 30 mm
    /// cutter faces the blank at, one pass each.
    fn faced(passes: &[f64]) -> Simulation {
        let (positions, triangles, faces) = cuboid([0.0; 3], [20.0, 20.0, 6.0]);
        let part = PartMesh::with_face_ids(positions, triangles, faces).unwrap();
        let moves: Vec<_> = passes
            .iter()
            .enumerate()
            .map(|(index, z)| feed(index, [-20.0, 10.0, *z], [40.0, 10.0, *z]))
            .collect();
        let blank = StockShape::Box {
            min: [0.0; 3],
            max: [20.0, 20.0, 10.0],
        };
        let settings = Settings {
            spacing: Some(0.25),
            finish_tolerance: 0.05,
        };
        simulate_poses(&moves, blank, &cutter(30.0), Some(&part), settings).unwrap()
    }

    fn context() -> Context<'static> {
        Context {
            setup: Some("top"),
            ops: &[],
            tolerance: 0.05,
            mesh_deflection: 0.0,
            excess: false,
        }
    }

    /// One setup cutting from +Z: every face that does not look down.
    fn from_above(_: Point, normal: Point) -> bool {
        dot(normal, UP) >= -0.2
    }

    fn floor() -> PartFeature {
        PartFeature {
            id: "step_levels:1".into(),
            name: "Floor".into(),
            faces: vec![1],
            depth: 1.0,
            share: 0.5,
        }
    }

    /// A floor the cutter never reached is not machined; one it reached is,
    /// and so is one it left an allowance on, thinner than the depth looked
    /// at: that is stock left, which is not reported.
    #[test]
    fn a_floor_is_machined_once_no_more_than_its_depth_of_stock_stands_on_it() {
        let uncut = features_not_cut(&faced(&[8.0]), &context(), &[floor()], &from_above);
        let [finding] = uncut.as_slice() else {
            panic!("{uncut:?}");
        };
        assert_eq!(finding.code, code::FEATURE_NOT_CUT);
        assert_eq!(finding.face, Some(1));
        assert_eq!(finding.severity, Severity::Warning);
        assert_eq!(
            finding.fingerprint.as_deref(),
            Some("feature:step_levels:1")
        );
        assert_eq!(finding.text(), "Floor is not machined");
        assert_eq!(crate::kind(finding), "left");
        let at = finding.at.as_ref().unwrap().xyz;
        assert!((at[2] - 7.0).abs() < 1e-9, "{at:?}");

        for passes in [&[8.0, 6.0][..], &[8.0, 6.5]] {
            let left = features_not_cut(&faced(passes), &context(), &[floor()], &from_above);
            assert!(left.is_empty(), "{passes:?}: {left:?}");
        }
    }

    /// A 20 x 20 x 6 bar along X whose top edge at Y20 has a 0.5 mm
    /// chamfer, as a closed mesh wound outward. Faces: 0 bottom, 1 the Y20
    /// wall, 2 the chamfer, 3 top, 4 the Y0 wall, 5 and 6 the ends.
    fn chamfered_bar() -> PartMesh {
        let section = [
            [0.0, 0.0],
            [20.0, 0.0],
            [20.0, 5.5],
            [19.5, 6.0],
            [0.0, 6.0],
        ];
        let mut positions = Vec::new();
        for x in [0.0, 20.0] {
            positions.extend(section.iter().map(|[y, z]| [x, *y, *z]));
        }
        let n = section.len() as u32;
        let mut triangles = Vec::new();
        let mut faces = Vec::new();
        for i in 0..n {
            let j = (i + 1) % n;
            // The section runs counterclockwise seen from +X, so each side
            // faces out going from x = 0 to x = 20.
            triangles.extend([[i, j, j + n], [i, j + n, i + n]]);
            faces.extend([i as usize; 2]);
        }
        for k in 1..n - 1 {
            triangles.push([0, k + 1, k]);
            triangles.push([n, n + k, n + k + 1]);
            faces.extend([5, 6]);
        }
        PartMesh::with_face_ids(positions, triangles, faces).unwrap()
    }

    /// A chamfer left as the blank's square edge is not machined, though
    /// its leftover is thinner than the stock's rays are apart; one a
    /// cutter took is.
    #[test]
    fn a_chamfer_left_square_is_not_machined() {
        let chamfer = PartFeature {
            id: "chamfers:2".into(),
            name: "Chamfer".into(),
            faces: vec![2],
            depth: 0.5 / 3.0,
            share: 0.25,
        };
        let replay = |moves: &[PoseMove]| {
            let blank = StockShape::Box {
                min: [0.0; 3],
                max: [20.0, 20.0, 6.0],
            };
            let settings = Settings {
                spacing: Some(0.3),
                finish_tolerance: 0.05,
            };
            simulate_poses(moves, blank, &cutter(4.0), Some(&chamfered_bar()), settings).unwrap()
        };
        let square = features_not_cut(&replay(&[]), &context(), &[chamfer.clone()], &from_above);
        assert_eq!(square.len(), 1, "{square:?}");
        assert_eq!(square[0].text(), "Chamfer is not machined");
        // A 4 mm cutter along the edge, its side at Y19.5 and its tip at
        // Z5.5, takes the whole corner the chamfer bevels.
        let along = feed(0, [-5.0, 21.5, 5.5], [25.0, 21.5, 5.5]);
        let cut = features_not_cut(&replay(&[along]), &context(), &[chamfer], &from_above);
        assert!(cut.is_empty(), "{cut:?}");
    }

    /// A face that looks away from every setup is not judged: the bottom of
    /// a part held in one setup is left for another, not forgotten.
    #[test]
    fn a_face_no_setup_looks_at_is_not_judged() {
        let bottom = PartFeature {
            faces: vec![0],
            ..floor()
        };
        let stock = faced(&[8.0]);
        assert!(features_not_cut(&stock, &context(), &[bottom.clone()], &from_above).is_empty());
        // The blank's bottom is the part's: nothing stands under it.
        assert!(features_not_cut(&stock, &context(), &[bottom], &|_, _| true).is_empty());
    }
}
