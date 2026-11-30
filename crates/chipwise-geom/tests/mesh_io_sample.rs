use chipwise_geom::mesh::io::{
    read_ascii_stl, read_binary_stl, read_stl, write_ascii_stl, write_binary_stl,
};
use chipwise_geom::mesh::sample::{record_tessellation, sample_surface, tessellation_deviation};
use chipwise_geom::mesh::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh};
use chipwise_geom::tolerance::{ToleranceStage, ToleranceUse};
use chipwise_geom::{Point3, Unit3};
use std::f64::consts::{FRAC_PI_4, PI, TAU};

fn plane_mesh() -> TriMesh {
    let vertices = vec![
        Point3::ZERO,
        Point3::X,
        Point3::Y,
        Point3::new(4.0, 0.0, 0.0),
        Point3::new(7.0, 0.0, 0.0),
        Point3::new(4.0, 1.0, 0.0),
    ];
    TriMesh::new(
        vertices,
        vec![[0, 1, 2], [3, 4, 5], [0, 0, 2]],
        vec![FaceId(4), FaceId(9), FaceId(9)],
        vec![
            FaceInfo {
                id: FaceId(4),
                hint: SurfaceHint::Plane {
                    normal: Unit3::Z,
                    offset_mm: 0.0,
                },
            },
            FaceInfo {
                id: FaceId(9),
                hint: SurfaceHint::Plane {
                    normal: Unit3::Z,
                    offset_mm: 0.125,
                },
            },
        ],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

#[test]
fn surface_sampling_is_area_weighted_seeded_and_sorted() {
    let mesh = plane_mesh();
    let samples = sample_surface(&mesh, 0.125, 94).unwrap();
    assert_eq!(samples, sample_surface(&mesh, 0.125, 94).unwrap());
    assert_ne!(samples, sample_surface(&mesh, 0.125, 95).unwrap());
    assert_eq!(samples.len(), 128);
    assert!(samples[..32].iter().all(|sample| sample.face == FaceId(4)));
    assert!(samples[32..].iter().all(|sample| sample.face == FaceId(9)));
    for sample in samples {
        let x = if sample.face == FaceId(4) {
            sample.point.x
        } else {
            (sample.point.x - 4.0) / 3.0
        };
        assert!(x >= 0.0 && sample.point.y >= 0.0 && x + sample.point.y <= 1.0);
        assert_eq!(sample.point.z, 0.0);
        assert_eq!(sample.normal, Unit3::Z);
    }
    for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::MIN_POSITIVE] {
        assert!(sample_surface(&mesh, invalid, 0).is_err());
    }
}

#[test]
fn ascii_and_binary_stl_round_trip_with_one_freeform_face() {
    let mesh = plane_mesh();
    let mut binary = Vec::new();
    let mut ascii = Vec::new();
    write_binary_stl(&mesh, &mut binary).unwrap();
    write_ascii_stl(&mesh, &mut ascii).unwrap();
    assert_eq!(binary.len(), 84 + 3 * 50);
    // Binary STL headers are arbitrary and may begin with the ASCII magic.
    binary[..8].copy_from_slice(b"solid   ");
    for payload in [binary.as_slice(), ascii.as_slice()] {
        let decoded = read_stl(payload).unwrap();
        assert_eq!(decoded.vertices(), mesh.vertices());
        assert_eq!(decoded.triangles(), mesh.triangles());
        assert_eq!(decoded.face_of(), &[FaceId(0); 3]);
        assert_eq!(decoded.faces().len(), 1);
        assert!(matches!(decoded.faces()[0].hint, SurfaceHint::Freeform));
        assert_eq!(decoded.triangle_normal(0), Some(Unit3::Z));
    }
    assert!(read_binary_stl(binary.as_slice()).is_ok());
    assert!(read_ascii_stl(ascii.as_slice()).is_ok());
    for length in 0..binary.len() {
        assert!(read_binary_stl(&binary[..length]).is_err());
        assert!(read_stl(&binary[..length]).is_err());
    }
    let footer = ascii
        .windows(8)
        .position(|part| part == b"endsolid")
        .unwrap();
    for length in 0..footer + 8 {
        assert!(read_ascii_stl(&ascii[..length]).is_err());
        assert!(read_stl(&ascii[..length]).is_err());
    }
    binary.push(0);
    assert!(read_binary_stl(binary.as_slice()).is_err());
}

#[test]
fn compact_json_preserves_face_assignments_and_analytic_hints() {
    let mesh = plane_mesh();
    let encoded = serde_json::to_string(&mesh).unwrap();
    assert!(encoded.contains(r#""face_of":[4,9,9]"#));
    assert!(encoded.contains(r#""hint":{"plane":{"normal":[0.0,0.0,1.0],"offset_mm":0.125}}"#));
    let decoded: TriMesh = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded.vertices(), mesh.vertices());
    assert_eq!(decoded.triangles(), mesh.triangles());
    assert_eq!(decoded.face_of(), mesh.face_of());
    assert_eq!(decoded.faces(), mesh.faces());
    assert!(serde_json::from_str::<TriMesh>(&encoded.replace("[0,1,2]", "[0,1,6]")).is_err());
}

#[test]
fn analytic_deviations_measure_plane_cylinder_cone_and_torus() {
    let plane = SurfaceHint::Plane {
        normal: Unit3::Z,
        offset_mm: 0.5,
    };
    let cylinder = SurfaceHint::Cylinder {
        axis_point: Point3::Y,
        axis: Unit3::X,
        radius_mm: 2.0,
    };
    let cone = SurfaceHint::Cone {
        apex: Point3::ZERO,
        axis: Unit3::Z,
        half_angle: FRAC_PI_4,
    };
    let torus = SurfaceHint::Torus {
        center: Point3::Z,
        axis: Unit3::Y,
        major_mm: 4.0,
        minor_mm: 2.0,
    };
    for (hint, point, distance) in [
        (plane, Point3::Z, 0.5),
        (cylinder, Point3::new(4.0, 4.5, 0.0), 1.5),
        (cone, Point3::new(3.0, 0.0, 1.0), 2.0_f64.sqrt()),
        (cone, Point3::NEG_Z, 1.0),
        (torus, Point3::new(4.0, 2.5, 1.0), 0.5),
    ] {
        let measured = tessellation_deviation(&hint, [[point; 3]]).unwrap();
        assert!((measured - distance).abs() < 1e-12);
    }
    let mut usage = ToleranceUse::default();
    record_tessellation(&plane_mesh(), &mut usage).unwrap();
    assert_eq!(usage.used(ToleranceStage::Tessellation), 0.125);
}

#[test]
fn spindle_torus_accepts_mesh_hints_and_measures_both_generating_branches() {
    let center = Point3::Z;
    let hint = SurfaceHint::Torus {
        center,
        axis: Unit3::Y,
        major_mm: 2.0,
        minor_mm: 3.0,
    };
    let face = FaceInfo {
        id: FaceId(17),
        hint,
    };
    let mesh = TriMesh::new(
        vec![center + Point3::X, center - Point3::X, center + Point3::Z],
        vec![[0, 1, 2]],
        vec![face.id],
        vec![face],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let json = serde_json::to_string(&mesh).unwrap();
    assert_eq!(
        serde_json::from_str::<TriMesh>(&json).unwrap().faces(),
        &[face]
    );

    for (radial, axial, expected) in [
        (5.0, 0.0, 0.0),
        (1.0, 0.0, 0.0),
        (2.5, 0.0, 1.5),
        (4.5, 0.0, 0.5),
        (1.5, 0.0, 0.5),
        (0.0, 5.0_f64.sqrt(), 0.0),
        (0.4, 1.8, 0.0),
    ] {
        let point = center + radial * Point3::X + axial * Point3::Y;
        let deviation = tessellation_deviation(&hint, [[point; 3]]).unwrap();
        assert!(
            (deviation - expected).abs() < 1e-12,
            "{point:?}: {deviation}"
        );
    }
}

#[test]
fn spindle_torus_distance_can_fit_when_the_meridian_center_distance_overflows() {
    let hint = SurfaceHint::Torus {
        center: Point3::ZERO,
        axis: Unit3::Z,
        major_mm: 1.0e308,
        minor_mm: 1.6e308,
    };
    let point = 8.0e307 * Point3::X;
    let deviation = tessellation_deviation(&hint, [[point; 3]]).unwrap();
    assert!((deviation / 2.0e307 - 1.0).abs() < 1e-12);
}

#[test]
fn uv_sphere_tessellation_deviation_agrees_with_analytic_sagitta() {
    let (bands, meridians, radius) = (24, 48, 8.0);
    let latitude_step = PI / f64::from(bands);
    let longitude_step = TAU / f64::from(meridians);
    let sphere_point = |i, j| {
        let (latitude_sine, latitude_cosine) = (f64::from(i) * latitude_step).sin_cos();
        let (longitude_sine, longitude_cosine) = (f64::from(j) * longitude_step).sin_cos();
        radius
            * Point3::new(
                latitude_sine * longitude_cosine,
                latitude_sine * longitude_sine,
                latitude_cosine,
            )
    };
    let mut triangles = Vec::new();
    for i in 0..bands {
        for j in 0..meridians {
            let (a, b, c, d) = (
                sphere_point(i, j),
                sphere_point(i + 1, j),
                sphere_point(i + 1, j + 1),
                sphere_point(i, j + 1),
            );
            triangles.extend([[a, b, c], [a, c, d]]);
        }
    }
    let deviation = tessellation_deviation(
        &SurfaceHint::Sphere {
            center: Point3::ZERO,
            radius_mm: radius,
        },
        triangles.iter().copied(),
    )
    .unwrap();
    // The longest chord midpoint is among the samples and gives a lower bound.
    let longest_chord = triangles
        .into_iter()
        .flat_map(|[a, b, c]| [a.distance(b), b.distance(c), c.distance(a)])
        .fold(0.0_f64, f64::max);
    let edge_sagitta = radius - (radius * radius - (longest_chord / 2.0).powi(2)).sqrt();
    // The plane normal to the middle of a patch at this radius or less bounds
    // all patch vertices and thus their convex combinations.
    let patch_sagitta = radius * (1.0 - (latitude_step / 2.0).cos() * (longitude_step / 2.0).cos());
    assert!(edge_sagitta <= deviation + 1e-12);
    assert!(deviation <= patch_sagitta + 1e-12);
    assert!((deviation - edge_sagitta).abs() <= patch_sagitta - edge_sagitta + 1e-12);
}

#[test]
fn ascii_stl_accepts_mixed_whitespace_and_uses_winding_instead_of_file_normals() {
    let ascii = b"solid first solid\r\nfacet\nnormal 0 0 -1 outer loop\n\
                 vertex 0 0 0 vertex 1 0 0 vertex 0 1 0\tendloop endfacet\n\
                 endsolid first solid\nsolid\nendsolid";
    let mesh = read_ascii_stl(ascii.as_slice()).unwrap();
    assert_eq!(mesh.triangles(), &[[0, 1, 2]]);
    assert_eq!(mesh.triangle_normal(0), Some(Unit3::Z));
}
