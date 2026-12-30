//! Geometry selection, chart containment and operation-local avoid zones.

use chipwise_geom::{
    FaceId, Point2, Point3, Polyline3, TriMesh, Unit3,
    plane2d::{Contour2, Region2},
    tolerance::{ToleranceBudget, ToleranceStage},
};
use serde::{Deserialize, Serialize};

mod footprint;
pub(crate) mod obstacles;
mod projection;
mod reach;
mod region;
mod track;
pub use track::{ContactDomain, TrackBreak, TrimChord};
pub(crate) use track::{Crossover, Track};

pub use reach::model_contact_domain;
pub(crate) use region::{SelectionRegion, derive_region};
pub use region::{copy_to_bounds, intersect_chart_regions};

fn mesh_triangles(mesh: &TriMesh) -> impl Iterator<Item = [Point3; 3]> + '_ {
    mesh.triangles()
        .iter()
        .map(|triangle| triangle.map(|id| mesh.vertices()[id as usize]))
}

/// Shortest continuous piece retained when selecting by face, height or
/// slope. Patterns can use the same limit to avoid placing a whole pass
/// inside the contact uncertainty at its two ends.
pub fn minimum_contact_length(tolerance: &ToleranceBudget) -> f64 {
    (2.0 * tolerance.share(ToleranceStage::Contact)).max(0.001)
}

/// Apply shared containment and avoid geometry to a pattern's tool-centre
/// region at the given level. The pattern has already resolved target faces.
/// Returns the clipped region and any authored tool-centre trace loops.
pub fn clip_pattern_region(
    job: &crate::pipeline::OpInput<'_>,
    env: &crate::pipeline::PlanEnv<'_>,
    region: Region2,
    depth: f64,
) -> Result<(Region2, Vec<Contour2>), crate::pipeline::PlanError> {
    if job.selection().containment.is_empty() && job.selection().avoid.is_empty() {
        return Ok((region, Vec::new()));
    }
    let input = crate::pipeline::OpInput {
        region: Some(&region),
        ..job.clone()
    };
    let selected = derive_region(&input, env, depth, true)?;
    Ok((selected.region.unwrap_or(region), selected.on))
}

/// Resolve planar hole mouths against an operation's selection. Each candidate
/// supplies its chart point, finished radius and whether its wall is targeted.
/// Volume and face avoid zones still require the linker's swept checks.
pub fn select_hole_mouths(
    job: &crate::pipeline::OpInput<'_>,
    env: &crate::pipeline::PlanEnv<'_>,
    mouths: &[(Point2, f64, bool)],
) -> Result<Vec<bool>, crate::pipeline::PlanError> {
    use crate::pipeline::PlanErrorKind;

    let select = job.selection();
    let boundaries = if select.containment.is_empty() {
        None
    } else {
        let boundary_selection = Selection {
            target: select.target.clone(),
            containment: select.containment.clone(),
            ..Selection::default()
        };
        let selected = job.with_selection(&boundary_selection);
        match derive_region(&selected.as_input(), env, job.depth, false) {
            Ok(region) => Some(region),
            Err(error) if error.kind == PlanErrorKind::RegionEmpty => None,
            Err(error) => return Err(error),
        }
    };
    let avoid_selection = Selection {
        avoid: select
            .avoid
            .iter()
            .filter(|zone| matches!(zone.geometry, AvoidGeometry::Boundary { .. }))
            .cloned()
            .collect(),
        ..Selection::default()
    };
    let avoid = job.with_selection(&avoid_selection);
    let avoid = derive_region(&avoid.as_input(), env, job.depth, false)?;
    let whole = matches!(select.target, Target::WholePart) && select.containment.is_empty();
    Ok(mouths
        .iter()
        .map(|&(point, radius, face_match)| {
            let inside = boundaries.as_ref().is_some_and(|region| {
                region.contains(job.chart, point, env.tolerance.total(), false)
            });
            (whole || face_match || inside)
                && avoid.signed_clearance(job.chart, point, false) > radius
        })
        .collect())
}

/// Geometry to machine and limits for a single operation.
///
/// The default selects the entire part. All geometry uses the same part or
/// chart frame as the operation. Distances are in millimetres and angles are
/// in radians.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Selection {
    /// Part geometry eligible for cutting contact.
    pub target: Target,
    /// Containment constraints, combined by intersection.
    pub containment: Vec<Boundary>,
    /// Geometry to keep clear during cutting and linking.
    pub avoid: Vec<Avoid>,
    /// Inclusive angle between the contact normal and the outward chart normal.
    pub slope: Option<(f64, f64)>,
    /// Inclusive signed depth along the chart normal.
    pub height: Option<(f64, f64)>,
}

impl Selection {
    pub(crate) fn has_filters(&self) -> bool {
        !matches!(self.target, Target::WholePart)
            || self.slope.is_some()
            || self.height.is_some()
            || !self.containment.is_empty()
            || self
                .avoid
                .iter()
                .any(|zone| matches!(zone.geometry, AvoidGeometry::Boundary { .. }))
    }
}

/// Which faces may provide the cutting contact.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// Use all faces of the part.
    #[default]
    WholePart,
    /// Use the faces with these identifiers from the operation's part mesh.
    Faces(Vec<FaceId>),
}

/// A closed boundary and the tool position it permits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boundary {
    /// Source of the closed boundary.
    pub geometry: BoundaryGeometry,
    /// Relationship of the tool to the boundary.
    pub tool: ToolContainment,
    /// Additional offset at the pass level in millimetres. Positive values
    /// tighten `Inside` and expand the outline in the other modes.
    #[serde(default)]
    pub offset: f64,
}

/// A boundary already in the chart or geometry to project into the chart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryGeometry {
    /// Closed contour in continuous chart coordinates. Periodic contours may
    /// use coordinates below zero or above one period to cross the seam.
    Chart(Contour2),
    /// A single filled selection with any number of outer loops and nested holes.
    /// Coordinates of all loops occupy the same continuous chart branch.
    ChartLoops(Vec<Contour2>),
    /// Closed part-frame edge loop with a repeated start point. Periodic
    /// projections unwrap each point to the branch nearest the preceding one.
    Part(Polyline3),
    /// Project the target faces, or the whole part for [`Target::WholePart`].
    TargetSilhouette,
    /// Project the incoming stock snapshot's boundary representation.
    StockSilhouette,
}

/// How a closed boundary constrains the tool center.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolContainment {
    /// Keep the center in the filled contour.
    Center,
    /// Keep the projected cutter footprint inside the filled contour.
    Inside,
    /// Permit the center to run up to a cutter radius beyond the filled area.
    Overhang,
    /// Keep the projected cutter footprint in the complement of the area.
    #[serde(rename = "exterior_only", alias = "outside")]
    Outside,
    /// Follow the boundary with the center.
    On,
}

/// A named operation-local keep-out zone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Avoid {
    /// Name reported at a blocking location.
    pub name: String,
    /// Geometry and tool surfaces covered by this zone.
    pub geometry: AvoidGeometry,
    /// Minimum clearance in millimetres. Zero still excludes touching.
    #[serde(default)]
    pub clearance: f64,
}

/// A physical keep-out or a chart-space exclusion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AvoidGeometry {
    /// Keep cutting surfaces clear of the listed part faces.
    Faces(Vec<FaceId>),
    /// Trim cutting passes to keep the cutter clear of these faces in three
    /// dimensions. Links must clear the faces, even outside a cutting pass.
    ProtectedFaces(Vec<FaceId>),
    /// Like protected faces, with the material left above each flat included
    /// in the obstacle. Only the separate avoid clearance applies laterally.
    ProtectedFlat {
        /// Owned flat faces in the part.
        faces: Vec<FaceId>,
        /// Positive height direction of the owning operation in part space.
        axis: Unit3,
        /// Height of stock left on those faces in mm.
        allowance_mm: f64,
    },
    /// Modeled material retained by the current floor finish. Cutting
    /// surfaces may finish tangentially to the retained stock.
    RetainedFlat {
        /// Floors owned by the current operation.
        faces: Vec<FaceId>,
        /// Positive height direction in part space.
        axis: Unit3,
        /// Height of retained stock, strictly positive.
        allowance_mm: f64,
    },
    /// Keep the entire tool assembly clear of this closed part-frame solid.
    Volume(TriMesh),
    /// Exclude the area of an offset chart-space loop from cutting passes.
    Boundary {
        /// Closed contour in continuous chart coordinates.
        contour: Contour2,
        /// Signed footprint offset applied before adding the clearance.
        tool: ToolContainment,
    },
}

impl ToolContainment {
    /// Signed expansion of the filled area to obtain a center limit for a
    /// normal cutter. For `Outside`, the expanded area is excluded.
    pub fn center_limit_offset(self, radius: f64, additional: f64) -> f64 {
        match self {
            Self::Inside => -radius - additional,
            Self::Overhang | Self::Outside => radius + additional,
            Self::Center | Self::On => additional,
        }
    }
}
