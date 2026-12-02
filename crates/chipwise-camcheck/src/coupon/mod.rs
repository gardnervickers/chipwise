//! Deterministic analytic coupons and their handwritten reference paths.

pub mod barrel;
pub mod blade;
mod cone;
pub mod floor;
mod groove;
mod pocket;
pub mod rest;
pub mod scallop;
pub mod slot;
mod sphere;
mod stepped;
pub mod swarf;
pub mod wall;

use std::collections::{BTreeMap, BTreeSet};

use chipwise_geom::{Curve3, FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh};
use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag};
use chipwise_tools::{BarrelGeometry, BarrelKind, Geometry, Holder, HolderSegment, Tool, ToolKind};

use crate::{Case, Error, ToolDefinition, case::geom_error};

/// Built-in cases in stable ID order.
pub fn cases() -> Vec<Case> {
    // Generators use authored constants and accept no external parameters.
    vec![
        cone::build().expect("built-in cone frustum geometry is valid"),
        groove::build().expect("built-in helical groove geometry is valid"),
        pocket::build().expect("built-in pocket geometry is valid"),
        rest::roughing().expect("built-in rest pocket is valid"),
        rest::finishing().expect("built-in rest finishing channel is valid"),
        rest::pencil().expect("built-in pencil channel is valid"),
        sphere::build().expect("built-in sphere cap geometry is valid"),
        stepped::build().expect("built-in stepped block geometry is valid"),
        floor::coupon(floor::Coupon::FilletedIsland)
            .expect("built-in filleted island floor is valid"),
        floor::coupon(floor::Coupon::TwoLevels).expect("built-in two-level floor is valid"),
        blade::build().expect("built-in turbine blade geometry is valid"),
        barrel::build(barrel::Surface::Plane)
            .expect("built-in barrel plane is valid")
            .0,
        barrel::build(barrel::Surface::Cylinder)
            .expect("built-in barrel cylinder is valid")
            .0,
        barrel::build(barrel::Surface::Sphere)
            .expect("built-in barrel sphere is valid")
            .0,
        scallop::acceptance_case(scallop::Surface::Plane).expect("built-in scallop plane is valid"),
        scallop::acceptance_case(scallop::Surface::Sphere)
            .expect("built-in scallop sphere is valid"),
        slot::coupon(slot::Coupon::ClosedWidth).expect("built-in cutter-width slot is valid"),
        slot::coupon(slot::Coupon::OpenNarrow).expect("built-in open slot is valid"),
        slot::coupon(slot::Coupon::DeepClosed).expect("built-in deep slot is valid"),
        swarf::tilted_plane().expect("built-in tilted plane wall is valid"),
        swarf::drafted_wall().expect("built-in drafted boss is valid"),
        swarf::cylinder().expect("built-in swarf cylinder is valid"),
        swarf::cone().expect("built-in swarf cone is valid"),
        swarf::twisted().expect("built-in twisted ruled wall is valid"),
        wall::coupon(wall::Coupon::PocketIsland)
            .expect("built-in pocket and island walls are valid"),
        wall::coupon(wall::Coupon::SteppedShoulder).expect("built-in stepped shoulder is valid"),
        wall::coupon(wall::Coupon::SharpPocket).expect("built-in sharp pocket is valid"),
    ]
}

/// Cases available for explicit selection and Lab display, including the full
/// prepared blade comparison in addition to the default replay corpus.
pub fn selectable_cases() -> Vec<Case> {
    let mut cases = cases();
    cases.push(blade::barrel_case().expect("built-in turbine blade barrel finish is valid"));
    cases
}

#[derive(Default)]
pub(super) struct MeshBuilder {
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    face_ids: Vec<FaceId>,
}

impl MeshBuilder {
    pub(super) fn tri(&mut self, points: [Point3; 3], face: u32) {
        let start = self.vertices.len() as u32;
        self.vertices.extend(points);
        self.triangles.push([start, start + 1, start + 2]);
        self.face_ids.push(FaceId(face));
    }

    pub(super) fn quad(&mut self, [a, b, c, d]: [Point3; 4], face: u32) {
        self.tri([a, b, c], face);
        self.tri([a, c, d], face);
    }

    pub(super) fn build(self) -> Result<TriMesh, Error> {
        self.build_with_hints(BTreeMap::new())
    }

    pub(super) fn build_with_hints(
        self,
        hints: BTreeMap<FaceId, SurfaceHint>,
    ) -> Result<TriMesh, Error> {
        let faces: BTreeSet<_> = self.face_ids.iter().copied().collect();
        TriMesh::new(
            self.vertices,
            self.triangles,
            self.face_ids,
            faces
                .into_iter()
                .map(|id| FaceInfo {
                    id,
                    hint: hints.get(&id).copied().unwrap_or(SurfaceHint::Freeform),
                })
                .collect(),
            MeshBuildOptions {
                drop_degenerate: true,
                weld_tolerance_mm: Some(1e-9),
            },
        )
        .map_err(geom_error)
    }
}

pub(crate) fn box_mesh(min: Point3, max: Point3) -> Result<TriMesh, Error> {
    let [x0, y0, z0] = min.to_array();
    let [x1, y1, z1] = max.to_array();
    let v = [
        Point3::new(x0, y0, z0),
        Point3::new(x1, y0, z0),
        Point3::new(x1, y1, z0),
        Point3::new(x0, y1, z0),
        Point3::new(x0, y0, z1),
        Point3::new(x1, y0, z1),
        Point3::new(x1, y1, z1),
        Point3::new(x0, y1, z1),
    ];
    let mut mesh = MeshBuilder::default();
    for (face, indices) in [
        [3, 2, 1, 0],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ]
    .into_iter()
    .enumerate()
    {
        mesh.quad(indices.map(|i| v[i]), face as u32);
    }
    mesh.build()
}

pub(super) fn tool(
    id: &str,
    number: u32,
    kind: ToolKind,
    diameter: f64,
    flute: f64,
    stickout: f64,
    holder: Option<(f64, f64)>,
) -> ToolDefinition {
    ToolDefinition {
        definition: Tool {
            id: id.to_owned(),
            number: Some(number),
            name: id.to_owned(),
            kind,
            geometry: Geometry {
                diameter: Some(diameter),
                shank_diameter: Some(diameter),
                flute_length: Some(flute),
                ..Geometry::default()
            },
            stickout: Some(stickout),
            ..Tool::default()
        },
        tool_number: number,
        holder: holder.map(|(diameter, length)| Holder {
            id: format!("{id}-holder"),
            name: format!("{id} holder"),
            segments: vec![HolderSegment {
                lower_diameter: diameter,
                upper_diameter: diameter,
                height: length,
            }],
            ..Holder::default()
        }),
    }
}

pub(super) fn taper_barrel(
    id: &str,
    tip_diameter: f64,
    profile_radius: f64,
    flute_length: f64,
    contact_zone_length: f64,
) -> ToolDefinition {
    let mut tool = tool(
        id,
        1,
        ToolKind::BarrelEndmill,
        tip_diameter,
        flute_length,
        flute_length + 10.0,
        None,
    );
    let geometry = &mut tool.definition.geometry;
    geometry.diameter = None;
    geometry.tip_diameter = Some(tip_diameter);
    geometry.taper_angle = Some(8.0);
    geometry.barrel = Some(BarrelGeometry {
        form: BarrelKind::Taper,
        profile_radius,
        contact_zone_length,
        crown_height: None,
    });
    tool
}

pub(super) fn line(from: Point3, to: Point3, kind: MoveKind, feed: Feed) -> Result<Move, Error> {
    Ok(Move {
        curve: Curve3::line(from, to).map_err(geom_error)?,
        kind,
        feed,
        tag: MoveTag::default(),
    })
}
