use chipwise_cutter::SegmentRole::{Cutting, NonCutting};
use chipwise_cutter::{BarrelForm, Cutter, CutterShape, Profile, ProfilePoint, ProfileSegment};
use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh};

pub const RADIUS: f64 = 3.0;
pub const TAPER: f64 = 0.5;
pub const LENGTH: f64 = 7.0;

pub struct Case {
    pub name: &'static str,
    pub cutter: Cutter,
    pub radii: Vec<f64>,
    pub height: fn(f64) -> f64,
    pub support: fn(f64) -> f64,
    pub tolerance: f64,
}

fn ball(r: f64) -> f64 {
    RADIUS - (RADIUS * RADIUS - r * r).max(0.0).sqrt()
}

fn ball_support(slope: f64) -> f64 {
    RADIUS * (slope.hypot(1.0) - 1.0)
}

fn flat_support(slope: f64) -> f64 {
    RADIUS * slope
}

fn tapered_ball_end() -> f64 {
    TAPER * (LENGTH - RADIUS) + RADIUS * TAPER.hypot(1.0)
}

fn tapered_ball_height(r: f64) -> f64 {
    let tangent_r = RADIUS / TAPER.hypot(1.0);
    if r <= tangent_r {
        ball(r)
    } else {
        RADIUS + (r - RADIUS * TAPER.hypot(1.0)) / TAPER
    }
}

fn barrel_height(r: f64) -> f64 {
    if r <= 2.0 {
        0.0
    } else {
        3.0 - (25.0 - (r + 2.0).powi(2)).max(0.0).sqrt()
    }
}

fn barrel_support(slope: f64) -> f64 {
    let r = (5.0 * slope / slope.hypot(1.0) - 2.0).clamp(2.0, 3.0);
    slope * r - barrel_height(r)
}

fn inner_height(r: f64) -> f64 {
    if r <= 0.5 {
        0.0
    } else {
        (4.0 - (r - 2.5).powi(2)).max(0.0).sqrt()
    }
}

fn generic_profile() -> Profile {
    let p = ProfilePoint::new;
    let bottom = p(0.5, 0.0);
    let knee = p(1.3, 1.6);
    Profile::new(vec![
        ProfileSegment::Line {
            start: p(0.0, 0.0),
            end: bottom,
            role: Cutting,
        },
        ProfileSegment::Arc {
            start: bottom,
            end: knee,
            center: p(2.5, 0.0),
            ccw: false,
            role: Cutting,
        },
        ProfileSegment::Line {
            start: knee,
            end: p(1.3, LENGTH),
            role: NonCutting,
        },
    ])
    .unwrap()
}

pub fn cases() -> Vec<Case> {
    let ball_tangent_r = RADIUS / TAPER.hypot(1.0);
    let tapered_end = tapered_ball_end();
    const EXACT: f64 = 1e-9;
    const NUMERIC: f64 = 1e-6;
    let case =
        |name, shape, radii: &[f64], height: fn(f64) -> f64, support: fn(f64) -> f64, tolerance| {
            Case {
                name,
                cutter: Cutter::new(shape, LENGTH).unwrap(),
                radii: radii.to_vec(),
                height,
                support,
                tolerance,
            }
        };
    use CutterShape::*;
    use std::f64::consts::FRAC_PI_2;
    vec![
        case(
            "flat",
            Flat { diameter: 6.0 },
            &[0.0, 1.0, 3.0],
            |_| 0.0,
            flat_support,
            EXACT,
        ),
        case(
            "ball",
            Ball { diameter: 6.0 },
            &[0.0, 1.0, 3.0],
            ball,
            ball_support,
            EXACT,
        ),
        case(
            "bull",
            Bull {
                diameter: 6.0,
                corner_radius: 1.0,
            },
            &[0.0, 2.0, 2.75, 3.0],
            |r| 1.0 - (1.0 - (r - 2.0).max(0.0).powi(2)).sqrt(),
            |slope| 2.0 * slope + slope.hypot(1.0) - 1.0,
            NUMERIC,
        ),
        case(
            "drill",
            Drill {
                diameter: 6.0,
                point_angle: FRAC_PI_2,
            },
            &[0.0, 1.2, 3.0],
            |r| r,
            |slope| 3.0 * (slope - 1.0).max(0.0),
            EXACT,
        ),
        case(
            "chamfer",
            Chamfer {
                diameter: 6.0,
                tip_diameter: 2.0,
                half_angle: FRAC_PI_2 / 2.0,
            },
            &[0.0, 1.0, 2.0, 3.0],
            |r| (r - 1.0).max(0.0),
            |slope| slope + 2.0 * (slope - 1.0).max(0.0),
            EXACT,
        ),
        case(
            "tapered flat",
            TaperedFlat {
                tip_diameter: 2.0,
                half_angle: TAPER.atan(),
                length: LENGTH,
            },
            &[0.0, 1.0, 2.0, 4.5],
            |r| (r - 1.0).max(0.0) / TAPER,
            |slope| slope + (LENGTH * TAPER) * (slope - 1.0 / TAPER).max(0.0),
            EXACT,
        ),
        case(
            "tapered ball",
            TaperedBall {
                ball_diameter: 6.0,
                half_angle: TAPER.atan(),
                length: LENGTH,
            },
            &[0.0, 1.0, ball_tangent_r, 4.0, tapered_end],
            tapered_ball_height,
            |slope| {
                if slope <= 1.0 / TAPER {
                    ball_support(slope)
                } else {
                    slope * tapered_ball_end() - LENGTH
                }
            },
            EXACT,
        ),
        case(
            "lollipop",
            Lollipop {
                diameter: 6.0,
                neck_diameter: 2.0,
            },
            &[0.0, 1.0, 2.0, 3.0],
            ball,
            ball_support,
            EXACT,
        ),
        case(
            "barrel",
            Barrel {
                form: BarrelForm::Tangent {
                    diameter: 6.0,
                    profile_radius: 5.0,
                    corner_radius: 0.0,
                    crown_height: 3.0,
                },
            },
            &[0.0, 2.0, 2.75, 3.0],
            barrel_height,
            barrel_support,
            NUMERIC,
        ),
        case(
            "dovetail",
            Dovetail {
                diameter: 6.0,
                neck_diameter: 2.0,
                half_angle: FRAC_PI_2 / 2.0,
                height: 2.0,
            },
            &[0.0, 1.0, 3.0],
            |_| 0.0,
            flat_support,
            EXACT,
        ),
        case(
            "T-slot",
            TSlot {
                diameter: 6.0,
                width: 1.5,
                neck_diameter: 2.0,
            },
            &[0.0, 1.0, 3.0],
            |_| 0.0,
            flat_support,
            EXACT,
        ),
        case(
            "generic inner arc",
            Generic(generic_profile()),
            &[0.0, 0.5, 0.8, 1.3],
            inner_height,
            |slope| (0.5 * slope).max(1.3 * slope - 1.6),
            NUMERIC,
        ),
    ]
}

pub fn mesh(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>) -> TriMesh {
    TriMesh::new(
        vertices,
        triangles.clone(),
        vec![FaceId(0); triangles.len()],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}
