//! Surface and flank contact objectives. Selections keep face identity, chart
//! boundaries, part-frame keep-outs and any slope and height limits together.

use chipwise_camcore::select::Selection;
use chipwise_geom::{Aabb2, FaceId, Point3};
use chipwise_ops_multiaxis::swarf::{SwarfInput, SwarfOptions};
use chipwise_ops_surface::{parallel::CuttingDirection, scallop::Source, steep_shallow::Bands};
use serde::{Deserialize, Serialize};

use crate::engine::OperationFrame;

/// A continuation across an enclosed opening, in part coordinates.
/// Its triangles are drive geometry only. Each retains the identity of a
/// surrounding face. No material, authorization or operation is added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SurfacePatch {
    pub faces: Vec<FaceId>,
    pub vertices: Vec<Point3>,
    pub triangles: Vec<[u32; 3]>,
    pub face_of: Vec<FaceId>,
}

/// A fixed-axis finish on a potentially nonplanar surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SurfaceIntent {
    pub frame: OperationFrame,
    /// Projected part bounds for searching for contacts, before containment.
    pub domain: Aabb2,
    /// Lowest permitted tool-tip Z in the operation frame, after tool
    /// support and any explicit or fixture limit. All bands share it.
    /// Contact height limits live in the selection.
    pub floor_z: f64,
    /// Stock requested along the surface normal.
    pub normal_offset_mm: f64,
    /// Contact and link planning tolerance. The job retains its own verification budget.
    pub finish_tolerance_mm: f64,
    /// Shared by the guide generator, contact solver and host preview.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<SurfacePatch>,
    /// Requested interpass height on the drive surface, in mm. When present,
    /// the usual row pitch and level stepdown cap the adaptive spacing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scallop_height_mm: Option<f64>,
    pub finish: SurfaceFinish,
}

/// Selected contacts and spacing objectives before sampling, trimming or linking.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceFinish {
    Guided {
        selection: Selection,
        rows: chipwise_ops_surface::guided::GuidedRows,
    },
    Parallel {
        selection: Selection,
        rows: ParallelRows,
    },
    Waterline {
        selection: Selection,
        levels: WaterlineLevels,
    },
    SteepShallow {
        /// Already intersected with the selected slope range. An empty band
        /// has no spacing objective and requires no settings for that pass.
        bands: Box<Bands<Selection>>,
        steep: Option<WaterlineLevels>,
        shallow: Option<ParallelRows>,
    },
    Scallop {
        selection: Selection,
        /// Nominal requested crest height. Trials may adjust guide spacing.
        cusp_mm: f64,
        /// Inside-out seeds are in the part frame.
        source: Source,
        spiral: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParallelRows {
    /// Extend the high end of the selected slope range by at most this
    /// surface distance on connected steep facets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossover_mm: Option<f64>,
    pub angle_rad: f64,
    pub stepover_mm: f64,
    pub direction: CuttingDirection,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaterlineLevels {
    pub stepdown_mm: f64,
    pub flat_stepover_mm: f64,
}

/// Flank contact between part-frame guides or on selected ruled faces.
/// The setup axis orients the rulings. Tool poses may vary along them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SwarfIntent {
    pub frame: OperationFrame,
    pub selection: Selection,
    pub source: SwarfInput,
    pub radial_offset_mm: f64,
    /// Includes the axial stop relative to each lower edge, ruling tolerance,
    /// maximum fanning and tilt and the cutting direction.
    pub options: SwarfOptions,
}

impl SurfacePatch {
    /// Construct the cutting surface over the physical part. Original
    /// triangle slots and face numbers stay valid, including faces below
    /// an opening. Consumers must keep the physical part for clearance.
    pub fn drive_mesh(
        patches: &[Self],
        part: &chipwise_geom::TriMesh,
    ) -> Result<chipwise_geom::TriMesh, String> {
        use chipwise_geom::{MeshBuildOptions, TriMesh};

        let mut vertices = part.vertices().to_vec();
        let mut triangles = part.triangles().to_vec();
        let mut face_of = part.face_of().to_vec();
        for patch in patches {
            let offset = u32::try_from(vertices.len()).map_err(|e| e.to_string())?;
            if patch.triangles.len() != patch.face_of.len()
                || patch
                    .triangles
                    .iter()
                    .flatten()
                    .any(|&i| i as usize >= patch.vertices.len() || i.checked_add(offset).is_none())
                || patch.face_of.iter().any(|id| {
                    !patch.faces.contains(id) || part.face_triangle_ranges(*id).is_empty()
                })
            {
                return Err("Invalid surface patch or missing supporting face.".into());
            }
            vertices.extend_from_slice(&patch.vertices);
            triangles.extend(
                patch
                    .triangles
                    .iter()
                    .map(|triangle| triangle.map(|id| id + offset)),
            );
            face_of.extend_from_slice(&patch.face_of);
        }
        TriMesh::new(
            vertices,
            triangles,
            face_of,
            part.faces().to_vec(),
            // The surrounding face and the extension must meet along
            // the same indexed edges for surface marching. Match the
            // exact weld used by the prepared part. Never round a gap.
            MeshBuildOptions {
                drop_degenerate: false,
                weld_tolerance_mm: Some(0.),
            },
        )
        .map_err(|e| e.to_string())
    }
}
