#![allow(dead_code)] // Shared by the pose and motion acceptance tests.

use chipwise_contact::{
    BoundaryPoint, BoundaryTriangle, ClearanceScene, ContactError, DistanceSource, MeshSource,
    ObstacleKind, ToolPose,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh, Unit3, Vec3,
};
use std::f64::consts::TAU;

pub mod mold;

pub const TOL: f64 = 0.0004;
pub const TOP: FaceId = FaceId(11);

// Forward the original source interface only. The default broad phase calls
// the old whole-solid AABB query on the same mesh and in the same order.
pub struct LegacyMesh<'mesh>(pub MeshSource<'mesh>);

impl DistanceSource for LegacyMesh<'_> {
    fn bounds(&self) -> Option<Aabb3> {
        self.0.bounds()
    }

    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
        self.0.nearest_boundary(point)
    }

    fn boundary_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> Result<(), ContactError> {
        self.0.boundary_candidates(bounds, visit)
    }

    fn contains(&self, point: Point3) -> bool {
        self.0.contains(point)
    }

    fn signed_distance_is_lipschitz(&self) -> bool {
        self.0.signed_distance_is_lipschitz()
    }

    fn outside_radius(&self, point: Point3, distance: f64) -> f64 {
        self.0.outside_radius(point, distance)
    }
}

#[derive(Default)]
struct Mesh {
    points: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    tags: Vec<FaceId>,
}

impl Mesh {
    fn vertex(&mut self, point: Point3) -> u32 {
        let index = self.points.len() as u32;
        self.points.push(point);
        index
    }

    fn triangle(&mut self, indices: [u32; 3], face: FaceId) {
        self.triangles.push(indices);
        self.tags.push(face);
    }

    fn quad(&mut self, [a, b, c, d]: [u32; 4], face: FaceId) {
        self.triangle([a, b, c], face);
        self.triangle([a, c, d], face);
    }

    fn build(self) -> TriMesh {
        let mut ids = self.tags.clone();
        ids.sort_unstable();
        ids.dedup();
        let faces = ids
            .into_iter()
            .map(|id| FaceInfo {
                id,
                hint: SurfaceHint::Freeform,
            })
            .collect();
        TriMesh::new(
            self.points,
            self.triangles,
            self.tags,
            faces,
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    fn rectangle(&mut self, min: Point3, max: Point3, z: f64) -> [u32; 4] {
        [
            (min.x, min.y),
            (max.x, min.y),
            (max.x, max.y),
            (min.x, max.y),
        ]
        .map(|(x, y)| self.vertex(Point3::new(x, y, z)))
    }

    fn ring(&mut self, radius: f64, z: f64, count: usize) -> Vec<u32> {
        (0..count)
            .map(|i| {
                let (sin, cos) = chipwise_trig::sin_cos(TAU * i as f64 / count as f64);
                self.vertex(Point3::new(radius * cos, radius * sin, z))
            })
            .collect()
    }
}

pub fn box_mesh(min: Point3, max: Point3) -> TriMesh {
    let mut mesh = Mesh::default();
    let bottom = mesh.rectangle(min, max, min.z);
    let top = mesh.rectangle(min, max, max.z);
    mesh.quad([bottom[3], bottom[2], bottom[1], bottom[0]], FaceId(10));
    mesh.quad(top, TOP);
    for i in 0..4 {
        let j = (i + 1) % 4;
        mesh.quad(
            [bottom[i], bottom[j], top[j], top[i]],
            FaceId(20 + i as u32),
        );
    }
    mesh.build()
}

pub fn floor() -> TriMesh {
    box_mesh(Point3::new(-5.0, -5.0, -0.4), Point3::new(5.0, 5.0, 0.0))
}

pub fn wall() -> TriMesh {
    box_mesh(Point3::new(-0.4, -5.0, -5.0), Point3::new(0.0, 5.0, 5.0))
}

pub fn pocket() -> TriMesh {
    let mut mesh = Mesh::default();
    let low = mesh.rectangle(Vec3::splat(-5.0), Vec3::splat(5.0), -1.0);
    let top = mesh.rectangle(Vec3::splat(-5.0), Vec3::splat(5.0), 6.0);
    let inner_min = Vec3::new(-1.25, -4.0, 0.0);
    let inner_max = Vec3::new(1.25, 4.0, 0.0);
    let lip = mesh.rectangle(inner_min, inner_max, 6.0);
    let floor = mesh.rectangle(inner_min, inner_max, 0.0);
    mesh.quad([low[3], low[2], low[1], low[0]], FaceId(10));
    mesh.quad(floor, FaceId(12));
    for i in 0..4 {
        let j = (i + 1) % 4;
        mesh.quad([top[i], top[j], lip[j], lip[i]], TOP);
        mesh.quad([low[i], low[j], top[j], top[i]], FaceId(20));
        mesh.quad([floor[j], floor[i], lip[i], lip[j]], FaceId(21));
    }
    mesh.build()
}

pub fn bore() -> TriMesh {
    let mut mesh = Mesh::default();
    let n = 64;
    let bottom = mesh.ring(4.0, -8.0, n);
    let top = mesh.ring(4.0, 0.0, n);
    let hole_bottom = mesh.ring(2.0, -8.0, n);
    let hole_top = mesh.ring(2.0, 0.0, n);
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.quad([top[i], top[j], hole_top[j], hole_top[i]], TOP);
        mesh.quad(
            [bottom[j], bottom[i], hole_bottom[i], hole_bottom[j]],
            FaceId(10),
        );
        mesh.quad([bottom[i], bottom[j], top[j], top[i]], FaceId(20));
        mesh.quad(
            [hole_bottom[j], hole_bottom[i], hole_top[i], hole_top[j]],
            FaceId(21),
        );
    }
    mesh.build()
}

/// A plate with a 5 mm through hole under a 9 mm counterbore, as in
/// the holes coupon: the hole's wall runs from z = 0 to the counterbore
/// floor at z = 7, and the counterbore opens at the top face, z = 10.
pub fn counterbored_hole() -> TriMesh {
    let mut mesh = Mesh::default();
    let n = 64;
    let outer_bottom = mesh.ring(8.0, 0.0, n);
    let outer_top = mesh.ring(8.0, 10.0, n);
    let counterbore_top = mesh.ring(4.5, 10.0, n);
    let counterbore_floor = mesh.ring(4.5, 7.0, n);
    let hole_top = mesh.ring(2.5, 7.0, n);
    let hole_bottom = mesh.ring(2.5, 0.0, n);
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.quad(
            [
                outer_top[i],
                outer_top[j],
                counterbore_top[j],
                counterbore_top[i],
            ],
            TOP,
        );
        mesh.quad(
            [
                counterbore_floor[j],
                counterbore_floor[i],
                counterbore_top[i],
                counterbore_top[j],
            ],
            FaceId(22),
        );
        mesh.quad(
            [
                counterbore_floor[i],
                counterbore_floor[j],
                hole_top[j],
                hole_top[i],
            ],
            FaceId(23),
        );
        mesh.quad(
            [hole_bottom[j], hole_bottom[i], hole_top[i], hole_top[j]],
            FaceId(21),
        );
        mesh.quad(
            [
                outer_bottom[j],
                outer_bottom[i],
                hole_bottom[i],
                hole_bottom[j],
            ],
            FaceId(10),
        );
        mesh.quad(
            [outer_bottom[i], outer_bottom[j], outer_top[j], outer_top[i]],
            FaceId(20),
        );
    }
    mesh.build()
}

pub fn boss() -> TriMesh {
    tessellated_boss(48, 1)
}

pub fn tessellated_boss(sides: usize, levels: usize) -> TriMesh {
    let mut mesh = Mesh::default();
    let bottom = mesh.ring(1.0, 0.0, sides);
    let mut rings = vec![bottom];
    for level in 1..=levels {
        rings.push(mesh.ring(1.0, 4.0 * level as f64 / levels as f64, sides));
    }
    let base = mesh.vertex(Point3::ZERO);
    let cap = mesh.vertex(Point3::Z * 4.0);
    for i in 0..sides {
        let j = (i + 1) % sides;
        for pair in rings.windows(2) {
            let bottom = &pair[0];
            let top = &pair[1];
            mesh.quad([bottom[i], bottom[j], top[j], top[i]], FaceId(21));
        }
        mesh.triangle([base, rings[0][j], rings[0][i]], FaceId(10));
        mesh.triangle([cap, rings[levels][i], rings[levels][j]], TOP);
    }
    mesh.build()
}

pub fn long_tool() -> Assembly {
    serde_json::from_value(serde_json::json!({
        "cutter": Cutter::new(CutterShape::Flat { diameter: 2.0 }, 8.0).unwrap(),
        "geometry": {
            "stickout": 65.0, "shank_diameter": 4.0, "neck": null,
            "gauge_length": null, "spindle_nose": null
        },
        "holder": {
            "id": "long-holder", "name": "Long holder",
            "segments": [{"lower_diameter": 16.0, "upper_diameter": 24.0, "height": 35.0}]
        }
    }))
    .unwrap()
}

pub fn peak() -> TriMesh {
    let mut mesh = Mesh::default();
    let base = mesh.rectangle(Vec3::splat(-0.7), Vec3::splat(0.7), 0.0);
    let peak = mesh.vertex(Point3::new(0.13, 0.0, 2.0));
    mesh.quad([base[3], base[2], base[1], base[0]], FaceId(10));
    for i in 0..4 {
        mesh.triangle([base[i], base[(i + 1) % 4], peak], FaceId(21));
    }
    mesh.build()
}

pub fn seamed_box() -> TriMesh {
    let closed = floor();
    let mut mesh = Mesh::default();
    for (index, &face) in closed.face_of().iter().enumerate() {
        let points = closed.triangle(index as u32).unwrap();
        let center = (points[0] + points[1] + points[2]) / 3.0;
        let shrunk = points.map(|point| mesh.vertex(point.lerp(center, 0.0008)));
        mesh.triangle(shrunk, face);
    }
    mesh.build()
}

pub fn part(mesh: &TriMesh, allowance: f64) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    scene.add_part("workpiece", mesh, 0.0, allowance).unwrap();
    scene
}

pub fn fixture(mesh: &TriMesh) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    scene
        .add_mesh("vise jaw", ObstacleKind::Fixture, mesh, 0.0)
        .unwrap();
    scene
}

pub fn at(x: f64, y: f64, z: f64) -> ToolPose {
    ToolPose {
        tip: Point3::new(x, y, z),
        axis: Unit3::Z,
    }
}

pub fn assembly(cutter: Cutter, stickout: f64, shank_diameter: f64) -> Assembly {
    Assembly::new(
        cutter,
        AssemblyGeometry {
            stickout,
            shank_diameter,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

pub fn with_holder() -> Assembly {
    // The holder type belongs to chipwise-tools. Exercise Assembly's wire
    // format so contact needs no direct dependency on that lower-level crate.
    serde_json::from_value(serde_json::json!({
        "cutter": Cutter::new(CutterShape::Flat { diameter: 1.0 }, 2.0).unwrap(),
        "geometry": {
            "stickout": 6.0, "shank_diameter": 1.4, "neck": null,
            "gauge_length": null, "spindle_nose": null
        },
        "holder": {
            "id": "test-holder", "name": "Test holder",
            "segments": [{"lower_diameter": 6.0, "upper_diameter": 6.0, "height": 2.0}]
        }
    }))
    .unwrap()
}

// A tube with intentionally missing caps. Winding can change at its opening
// without the tool coming near any actual triangle.
pub fn open_tube() -> TriMesh {
    let mut mesh = Mesh::default();
    let min = Vec3::splat(-1.0);
    let max = Vec3::splat(1.0);
    let bottom = mesh.rectangle(min, max, -2.0);
    let top = mesh.rectangle(min, max, 2.0);
    for i in 0..4 {
        let j = (i + 1) % 4;
        mesh.quad([bottom[i], bottom[j], top[j], top[i]], FaceId(21));
    }
    mesh.build()
}

pub fn stepped_tool(scale: f64) -> Assembly {
    serde_json::from_value(serde_json::json!({
        "cutter": Cutter::new(CutterShape::Bull {
            diameter: 3.0 * scale, corner_radius: 0.5 * scale
        }, 5.0 * scale).unwrap(),
        "geometry": {
            "stickout": 15.0 * scale,
            "shank_diameter": 4.0 * scale,
            "neck": {"diameter": 1.8 * scale, "length": 3.0 * scale},
            "gauge_length": null, "spindle_nose": null
        },
        "holder": {
            "id": "tapered-holder", "name": "Tapered holder",
            "segments": [{"lower_diameter": 12.0 * scale, "upper_diameter": 20.0 * scale,
                "height": 8.0 * scale}]
        }
    }))
    .unwrap()
}

pub fn tilted_axis(tilt: f64, azimuth: f64) -> Unit3 {
    Unit3::new(Vec3::new(
        chipwise_trig::sin(tilt) * chipwise_trig::cos(azimuth),
        chipwise_trig::sin(tilt) * chipwise_trig::sin(azimuth),
        chipwise_trig::cos(tilt),
    ))
    .unwrap()
}
