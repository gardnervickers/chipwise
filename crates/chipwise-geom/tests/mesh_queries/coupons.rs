//! Analytic indexed meshes with consistent outward winding and face hints.
#![allow(dead_code)] // Integration test binaries share these coupons.

use chipwise_geom::{
    FaceId, FaceInfo, MeshBuildOptions, Part, Point3, Rigid, SurfaceHint, TriMesh, Unit3, Vec3,
    glam::DQuat,
};
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

#[derive(Default)]
struct Coupon {
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    face_of: Vec<FaceId>,
    faces: Vec<FaceInfo>,
}

impl Coupon {
    fn vertex(&mut self, point: Point3) -> u32 {
        let index = self.vertices.len() as u32;
        self.vertices.push(point);
        index
    }

    fn face(&mut self, hint: SurfaceHint) -> FaceId {
        // Noncontiguous IDs expose accidental indexing by face ID.
        let id = FaceId(7 + self.faces.len() as u32 * 3);
        self.faces.push(FaceInfo { id, hint });
        id
    }

    fn triangle(&mut self, face: FaceId, triangle: [u32; 3]) {
        self.triangles.push(triangle);
        self.face_of.push(face);
    }

    fn quad(&mut self, face: FaceId, [a, b, c, d]: [u32; 4]) {
        self.triangle(face, [a, b, c]);
        self.triangle(face, [a, c, d]);
    }

    fn connect_rings(&mut self, face: FaceId, lower: &[u32], upper: &[u32]) {
        for i in 0..lower.len() {
            let j = (i + 1) % lower.len();
            self.quad(face, [lower[i], lower[j], upper[j], upper[i]]);
        }
    }

    fn fan(&mut self, face: FaceId, pole: u32, ring: &[u32], positive_z: bool) {
        for i in 0..ring.len() {
            let j = (i + 1) % ring.len();
            let edge = if positive_z {
                [ring[i], ring[j]]
            } else {
                [ring[j], ring[i]]
            };
            self.triangle(face, [pole, edge[0], edge[1]]);
        }
    }

    fn square(&mut self, half_side: f64, z: f64) -> [u32; 4] {
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, y)| self.vertex(Point3::new(x * half_side, y * half_side, z)))
    }

    fn circle(&mut self, radius: f64, z: f64, slices: usize) -> Vec<u32> {
        (0..slices)
            .map(|i| {
                let (sine, cosine) = (TAU * i as f64 / slices as f64).sin_cos();
                self.vertex(Point3::new(radius * cosine, radius * sine, z))
            })
            .collect()
    }

    fn build(self) -> TriMesh {
        TriMesh::new(
            self.vertices,
            self.triangles,
            self.face_of,
            self.faces,
            MeshBuildOptions::default(),
        )
        .unwrap()
    }
}

fn plane(normal: Unit3, offset_mm: f64) -> SurfaceHint {
    SurfaceHint::Plane { normal, offset_mm }
}

pub fn cube() -> TriMesh {
    let mut mesh = Coupon::default();
    let low = mesh.square(1.0, -1.0);
    let high = mesh.square(1.0, 1.0);
    let bottom = mesh.face(plane(Unit3::NEG_Z, 1.0));
    mesh.quad(bottom, [low[0], low[3], low[2], low[1]]);
    let top = mesh.face(plane(Unit3::Z, 1.0));
    mesh.quad(top, high);
    for (i, normal) in [Unit3::NEG_Y, Unit3::X, Unit3::Y, Unit3::NEG_X]
        .into_iter()
        .enumerate()
    {
        let j = (i + 1) % 4;
        let face = mesh.face(plane(normal, 1.0));
        mesh.quad(face, [low[i], low[j], high[j], high[i]]);
    }
    mesh.build()
}

pub fn tilted_cube_transform() -> Rigid<Part, Part> {
    Rigid::from_rotation_translation(
        DQuat::from_rotation_y(0.57) * DQuat::from_rotation_x(0.31),
        Vec3::new(1.4, -2.2, 1.6),
    )
    .unwrap()
}

pub fn tilted_cube() -> TriMesh {
    cube().transformed(&tilted_cube_transform()).unwrap()
}

pub fn uv_sphere(radius: f64, rings: usize, slices: usize) -> TriMesh {
    let mut mesh = Coupon::default();
    let face = mesh.face(SurfaceHint::Sphere {
        center: Point3::ZERO,
        radius_mm: radius,
    });
    let bottom = mesh.vertex(Point3::NEG_Z * radius);
    let mut previous = Vec::new();
    for i in 1..rings {
        let latitude = -PI / 2.0 + PI * i as f64 / rings as f64;
        let (sine, cosine) = latitude.sin_cos();
        let ring = mesh.circle(radius * cosine, radius * sine, slices);
        if previous.is_empty() {
            mesh.fan(face, bottom, &ring, false);
        } else {
            mesh.connect_rings(face, &previous, &ring);
        }
        previous = ring;
    }
    let top = mesh.vertex(Point3::Z * radius);
    mesh.fan(face, top, &previous, true);
    mesh.build()
}

pub fn icosphere(radius: f64, subdivisions: usize) -> TriMesh {
    let mut mesh = Coupon::default();
    let face = mesh.face(SurfaceHint::Sphere {
        center: Point3::ZERO,
        radius_mm: radius,
    });
    let golden_ratio = (1.0 + 5.0_f64.sqrt()) / 2.0;
    for p in [
        [-1.0, golden_ratio, 0.0],
        [1.0, golden_ratio, 0.0],
        [-1.0, -golden_ratio, 0.0],
        [1.0, -golden_ratio, 0.0],
        [0.0, -1.0, golden_ratio],
        [0.0, 1.0, golden_ratio],
        [0.0, -1.0, -golden_ratio],
        [0.0, 1.0, -golden_ratio],
        [golden_ratio, 0.0, -1.0],
        [golden_ratio, 0.0, 1.0],
        [-golden_ratio, 0.0, -1.0],
        [-golden_ratio, 0.0, 1.0],
    ] {
        mesh.vertex(Point3::from_array(p).normalize() * radius);
    }
    let mut triangles = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..subdivisions {
        let mut midpoints = BTreeMap::new();
        triangles = triangles
            .into_iter()
            .flat_map(|[a, b, c]| {
                let [ab, bc, ca] = [(a, b), (b, c), (c, a)].map(|(u, v)| {
                    *midpoints.entry((u.min(v), u.max(v))).or_insert_with(|| {
                        let midpoint = mesh.vertices[u as usize] + mesh.vertices[v as usize];
                        mesh.vertex(midpoint.normalize() * radius)
                    })
                });
                [[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]
            })
            .collect();
    }
    for triangle in triangles {
        mesh.triangle(face, triangle);
    }
    mesh.build()
}

pub fn cylinder(radius: f64, half_height: f64, slices: usize) -> TriMesh {
    let mut mesh = Coupon::default();
    let side = mesh.face(SurfaceHint::Cylinder {
        axis_point: Point3::ZERO,
        axis: Unit3::Z,
        radius_mm: radius,
    });
    let low = mesh.circle(radius, -half_height, slices);
    let high = mesh.circle(radius, half_height, slices);
    mesh.connect_rings(side, &low, &high);
    let bottom = mesh.face(plane(Unit3::NEG_Z, half_height));
    let top = mesh.face(plane(Unit3::Z, half_height));
    let bottom_center = mesh.vertex(Point3::NEG_Z * half_height);
    let top_center = mesh.vertex(Point3::Z * half_height);
    mesh.fan(bottom, bottom_center, &low, false);
    mesh.fan(top, top_center, &high, true);
    mesh.build()
}

pub fn cone(radius: f64, height: f64, slices: usize) -> TriMesh {
    let mut mesh = Coupon::default();
    let side = mesh.face(SurfaceHint::Cone {
        apex: Point3::Z * height,
        axis: Unit3::NEG_Z,
        half_angle: radius.atan2(height),
    });
    let rim = mesh.circle(radius, 0.0, slices);
    let apex = mesh.vertex(Point3::Z * height);
    mesh.fan(side, apex, &rim, true);
    let bottom = mesh.face(plane(Unit3::NEG_Z, 0.0));
    let bottom_center = mesh.vertex(Point3::ZERO);
    mesh.fan(bottom, bottom_center, &rim, false);
    mesh.build()
}

pub fn torus(major: f64, minor: f64, rings: usize, slices: usize) -> TriMesh {
    let mut mesh = Coupon::default();
    let face = mesh.face(SurfaceHint::Torus {
        center: Point3::ZERO,
        axis: Unit3::Z,
        major_mm: major,
        minor_mm: minor,
    });
    let mut grid = Vec::new();
    for i in 0..rings {
        let (sin_u, cos_u) = (TAU * i as f64 / rings as f64).sin_cos();
        for j in 0..slices {
            let (sin_v, cos_v) = (TAU * j as f64 / slices as f64).sin_cos();
            let radius = major + minor * cos_v;
            grid.push(mesh.vertex(Point3::new(radius * cos_u, radius * sin_u, minor * sin_v)));
        }
    }
    let index = |i: usize, j: usize| grid[(i % rings) * slices + j % slices];
    for i in 0..rings {
        for j in 0..slices {
            mesh.quad(
                face,
                [
                    index(i, j),
                    index(i + 1, j),
                    index(i + 1, j + 1),
                    index(i, j + 1),
                ],
            );
        }
    }
    mesh.build()
}

pub fn box_with_hole() -> TriMesh {
    let mut mesh = Coupon::default();
    let outer_low = mesh.square(2.0, -1.0);
    let outer_high = mesh.square(2.0, 1.0);
    let inner_low = mesh.square(1.0, -1.0);
    let inner_high = mesh.square(1.0, 1.0);
    let top = mesh.face(plane(Unit3::Z, 1.0));
    let bottom = mesh.face(plane(Unit3::NEG_Z, 1.0));
    for (i, normal) in [Unit3::NEG_Y, Unit3::X, Unit3::Y, Unit3::NEG_X]
        .into_iter()
        .enumerate()
    {
        let j = (i + 1) % 4;
        let outer = mesh.face(plane(normal, 2.0));
        let inner = mesh.face(plane(-normal, -1.0));
        mesh.quad(
            outer,
            [outer_low[i], outer_low[j], outer_high[j], outer_high[i]],
        );
        mesh.quad(
            inner,
            [inner_low[j], inner_low[i], inner_high[i], inner_high[j]],
        );
        mesh.quad(
            top,
            [outer_high[i], outer_high[j], inner_high[j], inner_high[i]],
        );
        mesh.quad(
            bottom,
            [outer_low[j], outer_low[i], inner_low[i], inner_low[j]],
        );
    }
    mesh.build()
}
