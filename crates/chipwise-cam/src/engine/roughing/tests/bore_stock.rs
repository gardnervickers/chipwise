//! Cylindrical bore dimensions measured on the posted cutter sweep and residual stock.

use std::f64::consts::TAU;

use chipwise_camcheck::{
    Case,
    gate::{Gate, Location},
    sweep::Sweep,
};
use chipwise_geom::{Part as PartFrame, Point2, Point3, PointIn, Rigid, Vec3, VecIn};
use chipwise_ops_prismatic::adaptive::PlanarBore;
use chipwise_sim::{part::PartMesh, stock::Simulation, tool::Tool};
use serde::Serialize;

use crate::Part;

use super::super::bores::model_bores;

const TOLERANCE_MM: f64 = 0.015;
const WALL_PROBES: usize = 96;

#[derive(Serialize)]
pub(super) struct BoreStock {
    centre_xy_mm: [f64; 2],
    finished_diameter_mm: f64,
    model_z_range_mm: [f64; 2],
    enclosed_top_z_mm: Option<f64>,
    max_swept_diameter_mm: f64,
    min_remaining_radial_stock_mm: f64,
    stock_slices: Vec<BoreSlice>,
    #[serde(skip)]
    location: Location,
}

#[derive(Serialize)]
struct BoreSlice {
    z_mm: f64,
    min_open_diameter_mm: f64,
    max_open_diameter_mm: f64,
}

impl BoreStock {
    pub(super) fn gates(&self, allowance: f64) -> [Gate; 3] {
        let [x, y] = self.centre_xy_mm;
        let diameter = self.finished_diameter_mm;
        let label = |gate| format!("{gate} Ø{diameter:.3} at ({x:.3}, {y:.3})");
        [
            Gate::at_least(
                label("bore radial allowance"),
                "min_remaining_radial_stock_mm",
                Some(self.min_remaining_radial_stock_mm),
                allowance.min(diameter / 2.0) - TOLERANCE_MM,
                Some(self.location.clone()),
            ),
            Gate::at_most(
                label("bore radial stock upper bound"),
                "min_remaining_radial_stock_mm",
                Some(self.min_remaining_radial_stock_mm),
                diameter / 2.0,
                Some(self.location.clone()),
            ),
            Gate::at_most(
                label("bore remains for dedicated operation"),
                "max_swept_diameter_mm",
                Some(self.max_swept_diameter_mm),
                2.0 * TOLERANCE_MM,
                Some(self.location.clone()),
            ),
        ]
    }
}

pub(super) fn measure(part: &Part, case: &Case, sweep: &Sweep, tool: &Tool) -> Vec<BoreStock> {
    let work_from_part = case.transforms[0].rigid;
    let bores = model_bores(part, work_from_part);
    if bores.is_empty() {
        return Vec::new();
    }
    let work_point = |point| work_from_part.apply_point(PointIn::new(point)).into_inner();
    let model = PartMesh::new(
        case.part
            .vertices()
            .iter()
            .copied()
            .map(|p| work_point(p).to_array())
            .collect(),
        case.part.triangles().to_vec(),
    )
    .unwrap();
    let segments: Vec<_> = sweep
        .motion
        .moves
        .iter()
        .filter(|motion| !motion.rapid && Some(tool.number) == motion.tool)
        .map(|motion| {
            [motion.from, motion.to].map(|pose| {
                let axis = work_from_part
                    .apply_vec(VecIn::new(Vec3::from_array(pose.axis)))
                    .into_inner();
                assert!(axis.distance(Vec3::Z) < 1e-8);
                work_point(Point3::from_array(pose.tip))
            })
        })
        .collect();
    let part_from_work = work_from_part.inverse();
    bores
        .into_iter()
        .map(|bore| {
            let enclosed_top = enclosed_wall_top(&model, bore);
            let opening = max_swept_radius(
                bore,
                bore.top,
                &segments,
                tool.diameter * 0.5,
                tool.flute_length,
            );
            let depth = bore.top - bore.bottom;
            let inset = (depth / 8.0).min(0.05);
            let stock_slices = [
                bore.top - inset,
                (bore.top + bore.bottom) / 2.0,
                bore.bottom + inset,
            ]
            .map(|z| stock_slice(&sweep.simulation, part_from_work, bore, z))
            .into();
            let point = part_from_work
                .apply_point(PointIn::new(bore.centre.extend(bore.bottom + inset)))
                .into_inner();
            BoreStock {
                centre_xy_mm: bore.centre.to_array(),
                finished_diameter_mm: 2.0 * bore.radius,
                model_z_range_mm: [bore.bottom, bore.top],
                enclosed_top_z_mm: enclosed_top,
                max_swept_diameter_mm: 2.0 * opening,
                min_remaining_radial_stock_mm: bore.radius - opening,
                stock_slices,
                location: Location::at(point),
            }
        })
        .collect()
}

fn enclosed_wall_top(model: &PartMesh, bore: PlanarBore) -> Option<f64> {
    let lower = bore.bottom + ((bore.top - bore.bottom) / 4.0).min(0.05);
    // A trimmed bore may open into a neighboring pocket for part of its
    // circumference. Only the complete wall has a cylindrical stock limit.
    (0..WALL_PROBES).try_fold(bore.top, |top, i| {
        let direction = Point2::from_angle(TAU * (i as f64 + 0.5) / WALL_PROBES as f64);
        let xy = (bore.centre + direction * (bore.radius + TOLERANCE_MM)).to_array();
        let column = model.crossings(xy);
        let point = [xy[0], xy[1], lower];
        if model.contains_with_vertical(point, &column) != Some(true) {
            return None;
        }
        column
            .into_iter()
            .find(|height| *height > lower)
            .map(|height| top.min(height))
    })
}

fn max_swept_radius(
    bore: PlanarBore,
    top: f64,
    segments: &[[Point3; 2]],
    radius: f64,
    flute_length: f64,
) -> f64 {
    // Clip the cutter-tip segments to the depths at which their flutes
    // intersect the cylindrical bore. Faces at a pocket floor or shoulder
    // are tangent to the slab and contribute no volume.
    let low = bore.bottom - flute_length + 1e-7;
    let high = top - 1e-7;
    segments
        .iter()
        .filter_map(|&[from, to]| {
            let [a, b] = if from.z <= to.z {
                [from, to]
            } else {
                [to, from]
            };
            if a.z > high || b.z < low {
                return None;
            }
            let dz = b.z - a.z;
            let [a, b] = if dz > 0.0 {
                [
                    a.lerp(b, ((low - a.z) / dz).max(0.0)),
                    a.lerp(b, ((high - a.z) / dz).min(1.0)),
                ]
            } else {
                [a, b]
            };
            let a = a.truncate() - bore.centre;
            let b = b.truncate() - bore.centre;
            let delta = b - a;
            let t = if delta == Point2::ZERO {
                0.0
            } else {
                (-a.dot(delta) / delta.length_squared()).clamp(0.0, 1.0)
            };
            let closest = (a + t * delta).length();
            if closest >= bore.radius + radius {
                return None;
            }
            // The radial norm on a filled capsule is continuous. If the
            // capsule intersects the bore, it reaches every radius between
            // its nearest overlap and this farthest point.
            Some((a.length().max(b.length()) + radius).min(bore.radius))
        })
        .fold(0.0, f64::max)
}

fn stock_slice(
    stock: &Simulation,
    part_from_work: Rigid<PartFrame, PartFrame>,
    bore: PlanarBore,
    z: f64,
) -> BoreSlice {
    let occupied = |p: Point2| {
        let point = part_from_work
            .apply_point(PointIn::new(p.extend(z)))
            .into_inner();
        stock.contains(point.to_array(), f64::INFINITY)
    };
    let mut min_radius: f64 = 0.0;
    let mut max_radius: f64 = 0.0;
    if !occupied(bore.centre) {
        min_radius = bore.radius;
        let radial_steps = (bore.radius / 0.05).ceil() as usize;
        for i in 0..48 {
            let direction = Point2::from_angle(TAU * (i as f64 + 0.5) / 48.0);
            let mut clear: f64 = 0.0;
            for step in 1..=radial_steps {
                let radius = step as f64 * bore.radius / radial_steps as f64;
                if occupied(bore.centre + radius * direction) {
                    break;
                }
                clear = radius;
            }
            min_radius = min_radius.min(clear);
            max_radius = max_radius.max(clear);
        }
    }
    BoreSlice {
        z_mm: z,
        min_open_diameter_mm: 2.0 * min_radius,
        max_open_diameter_mm: 2.0 * max_radius,
    }
}

#[test]
fn bore_stock_gate_detects_cutting_through_the_radial_allowance() {
    let bore = PlanarBore {
        centre: Point2::ZERO,
        radius: 7.5,
        top: -1.0,
        bottom: -9.0,
    };
    let check = |x: f64| {
        let path = [[Point3::new(x, 0.0, -0.5), Point3::new(x, 0.0, -6.0)]];
        let opening = max_swept_radius(bore, bore.top, &path, 6.0, 20.0);
        BoreStock {
            centre_xy_mm: [0.0; 2],
            finished_diameter_mm: 15.0,
            model_z_range_mm: [bore.bottom, bore.top],
            enclosed_top_z_mm: Some(bore.top),
            max_swept_diameter_mm: 2.0 * opening,
            min_remaining_radial_stock_mm: bore.radius - opening,
            stock_slices: Vec::new(),
            location: Location::default(),
        }
        .gates(0.3)
        .map(|gate| gate.pass)
    };
    assert_eq!(check(15.0), [true, true, true]);
    assert_eq!(check(0.0), [true, true, false]);
    assert_eq!(check(1.8), [false, true, false]);
}
