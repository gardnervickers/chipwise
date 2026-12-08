use std::f64::consts::TAU;

use chipwise_camcore::{
    axis::{AxisCtx, AxisFreedom, AxisPolicy, AxisRequest, PassPoint},
    chart::PlaneChart,
    link::{EntryStyle, LinkOptions},
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::PlanError,
};
use chipwise_gate::{GateRun, Slice};
use chipwise_geom::{Point3, Polyline3, Rigid, Unit3, Vec3, glam::DQuat};
use chipwise_toolpath::{MoveKind, Span};

use super::{coupon_case, cut_spans, operation, stock_entry};

const CENTER: Point3 = Vec3::new(0.0, 0.0, -7.0);
const SPHERE_RADIUS: f64 = 9.0;
const OUTSIDE_RING: f64 = 4.2;

struct Contours;

impl Pattern for Contours {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok([0.75_f64, 1.85, 3.0, OUTSIDE_RING]
            .into_iter()
            .enumerate()
            .map(|(id, radius)| {
                let z = CENTER.z + (SPHERE_RADIUS.powi(2) - radius.powi(2)).sqrt();
                let points = (0..=96)
                    .map(|i| {
                        let theta = TAU * (f64::from(i) / 96.0 - 1.0 / 24.0);
                        let (sin, cos) = theta.sin_cos();
                        Point3::new(radius * cos, radius * sin, z)
                    })
                    .collect();
                Pass::Guide {
                    info: PassInfo::cut(id as u32, 0.0),
                    path: Polyline3::new(points).unwrap(),
                    projection: None,
                }
            })
            .collect())
    }
}

struct FreeAxis;

impl AxisPolicy for FreeAxis {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        let normal = Unit3::new(at.guide - CENTER).unwrap();
        // Rotate the requested axes off the coupon normals. The outer ring
        // passes through the machine's neutral-axis pole after entry.
        let angle = -(OUTSIDE_RING / SPHERE_RADIUS).asin();
        let desired = Unit3::new(DQuat::from_rotation_y(angle) * normal.get()).unwrap();
        AxisRequest::new(desired, AxisFreedom::Flexible)
    }
}

#[test]
fn sphere_contours_on_all_three_five_axis_profiles() {
    let case = coupon_case("coupon/sphere-cap/ball6");
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let op = operation(&case, "sphere-contours", &chart, &Contours, &FreeAxis);
    for (machine, dialect) in [
        ("xyzac-table-table", "iso-tcp"),
        ("xyzbc-head-table", "linuxcnc-tcp"),
        ("xyzbc-head-head", "iso-tcp"),
    ] {
        // The first profile also posts the same bytes twice.
        let verify: fn(&Slice<'_>) -> Result<GateRun, String> = if machine == "xyzac-table-table" {
            GateRun::verify_twice
        } else {
            GateRun::verify
        };
        let report = verify(&Slice {
            preparation: &[],
            case: &case,
            operation: &op,
            machine,
            dialect,
            setup: Default::default(),
            assembly: None,
            target_faces: &["cap".into()],
            spacing_mm: 0.22,
            link_options: LinkOptions {
                entry: vec![
                    EntryStyle::Helix {
                        radius_fraction: 0.35,
                        ramp_angle: 20.0_f64.to_radians(),
                    },
                    EntryStyle::FromOutsideStock { max_distance: 24.0 },
                ],
                ..stock_entry()
            },
        })
        .unwrap_or_else(|err| panic!("{machine}/{dialect}: {err}"));
        let path = report.canonical.unwrap();
        let samples: Vec<_> = cut_spans(&path)
            .filter_map(|span| match span {
                Span::Simultaneous { samples, .. } => Some(samples),
                _ => None,
            })
            .flatten()
            .collect();
        assert!(
            samples
                .iter()
                .any(|sample| sample.axis.angle_to(&Unit3::Z) < 1e-5)
        );
        assert!(
            samples
                .iter()
                .any(|sample| sample.axis.angle_to(&Unit3::Z) > 0.6)
        );
        let lowered = report.lowered.unwrap();
        assert!(lowered.moves().any(|motion| {
            motion.semantic == MoveKind::Cut
                && motion.to[5] != motion.from[5]
                && motion.to[3..5] != motion.from[3..5]
        }));
        assert!(
            lowered
                .moves()
                .any(|motion| { motion.semantic == MoveKind::Cut && motion.flags.singular_hold })
        );
    }
}
