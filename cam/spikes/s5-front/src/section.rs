//! Planar interchange format shared by the baseline dump and future planners.
//! Coordinates are signed chart millimetres. Every point after the first tags
//! the chord from the previous point with its move kind. The first is an anchor.

use serde::{Deserialize, Serialize};

pub type Point = [f64; 2];
pub type Polylines = Vec<Vec<Point>>;
pub type Path = Vec<PathPoint>;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PassFamily {
    OffsetRing,
    OneWayOffset,
    WallOffset,
    Spiral,
    #[serde(rename = "spiral_to_offset")]
    SpiralToOffset,
    Trochoid,
    CornerPeel,
    LeftoverArc,
    Unclassified,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PassTag {
    /// Chord indices are destination point indices in the emitted path.
    pub first_chord: usize,
    pub last_chord: usize,
    pub family: PassFamily,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LeadTag {
    /// A lead may contain loaded Cut and swept-clear Lead or Link chords.
    pub first_chord: usize,
    pub last_chord: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExceptionKind {
    TrimmedEnd,
    Lead,
    Corner,
    RegionSwitch,
    Family,
    TinyMove,
    ShortFamilyPass,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PathException {
    pub kind: ExceptionKind,
    pub first_chord: usize,
    pub last_chord: usize,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum MoveKind {
    Rapid,
    Lead,
    Plunge,
    Ramp,
    Cut,
    WallContour,
    Link,
    Retract,
}

impl MoveKind {
    pub fn is_cut_pass(self) -> bool {
        matches!(self, Self::Cut | Self::WallContour)
    }

    pub fn is_entry(self) -> bool {
        matches!(self, Self::Plunge | Self::Ramp)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct PathPoint {
    pub x: f64,
    pub y: f64,
    pub z_chart_depth: f64,
    pub kind: MoveKind,
}

impl PathPoint {
    pub fn xy(self) -> Point {
        [self.x, self.y]
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum Orientation {
    /// Closed loops use a nonzero winding fill. Their closing chord is implicit.
    #[serde(rename = "ccw_outer_cw_holes")]
    CcwOuterCwHoles,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum EdgeKind {
    Open,
    Closed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Edge {
    pub kind: EdgeKind,
    /// An open polyline, even when the boundary is classified as a closed wall.
    pub points: Vec<Point>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Approximation {
    pub chord_error_mm: f64,
    pub quantization_grid_mm: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct RegionApproximation {
    #[serde(default)]
    pub approximation: Approximation,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Section {
    pub orientation: Orientation,
    pub stock_polylines: Polylines,
    pub removable_polylines: Polylines,
    pub centre_domain_polylines: Polylines,
    pub wall_offset_polylines: Polylines,
    pub protected_polylines: Polylines,
    #[serde(rename = "protected", default, skip_serializing_if = "Option::is_none")]
    pub protected_geometry: Option<RegionApproximation>,
    #[serde(
        rename = "wall_offset",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub wall_geometry: Option<RegionApproximation>,
    #[serde(
        rename = "centre_domain",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub domain_geometry: Option<RegionApproximation>,
    /// Additional taper cuts use only the recorded centre domain and its
    /// cutter-reachable stock as their material-removal target.
    #[serde(default)]
    pub local_refinement: bool,
    #[serde(default)]
    pub approach_stock_polylines: Option<Polylines>,
    pub edges: Vec<Edge>,
}

impl Section {
    pub(crate) fn scale_approximation(&mut self, factor: f64) {
        for region in [
            &mut self.protected_geometry,
            &mut self.wall_geometry,
            &mut self.domain_geometry,
        ]
        .into_iter()
        .flatten()
        {
            region.approximation.chord_error_mm *= factor;
            region.approximation.quantization_grid_mm *= factor;
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Level {
    pub level: usize,
    pub top: f64,
    pub depth: f64,
    pub tool_radius: f64,
    pub stepover: f64,
    pub max_engagement_rad: f64,
    /// Optional roughing operation tolerance for linear toolpath tessellation.
    /// Kept in physical millimetres in an intrinsic planning chart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toolpath_tolerance_mm: Option<f64>,
    pub section: Section,
    pub before_path: Path,
}

impl Level {
    pub fn stepdown(&self) -> f64 {
        self.top - self.depth
    }

    pub fn validate(&self, path: &[PathPoint]) -> Result<(), &'static str> {
        if !self.stepdown().is_finite() || self.stepdown() <= 0.0 {
            return Err("top and depth must define a positive stepdown");
        }
        if !(self.tool_radius.is_finite()
            && self.tool_radius > 0.0
            && self.stepover.is_finite()
            && self.stepover > 0.0
            && self.stepover <= 2.0 * self.tool_radius
            && self.max_engagement_rad > 0.0
            && self.max_engagement_rad <= std::f64::consts::PI)
        {
            return Err("invalid cutter radius, stepover, or engagement aim");
        }
        if self
            .toolpath_tolerance_mm
            .is_some_and(|value| !value.is_finite() || value <= 0.0)
        {
            return Err("invalid roughing toolpath tolerance");
        }
        let section = &self.section;
        let regions = [
            &section.stock_polylines,
            &section.removable_polylines,
            &section.centre_domain_polylines,
            &section.wall_offset_polylines,
            &section.protected_polylines,
        ]
        .into_iter()
        .chain(section.approach_stock_polylines.iter());
        if regions.flatten().any(|points| {
            points.len() < 3 || points.iter().flatten().any(|value| !value.is_finite())
        }) || section.edges.iter().any(|edge| {
            edge.points.len() < 2 || edge.points.iter().flatten().any(|value| !value.is_finite())
        }) {
            return Err("invalid section polyline");
        }
        if path.iter().any(|point| {
            !point.x.is_finite() || !point.y.is_finite() || !point.z_chart_depth.is_finite()
        }) {
            return Err("nonfinite path point");
        }
        Ok(())
    }
}

pub fn bounds(loops: &[Vec<Point>]) -> Option<(Point, Point)> {
    let mut points = loops.iter().flatten().copied();
    let first = points.next()?;
    Some(points.fold((first, first), |(low, high), point| {
        (
            [low[0].min(point[0]), low[1].min(point[1])],
            [high[0].max(point[0]), high[1].max(point[1])],
        )
    }))
}

pub fn segments(loops: &[Vec<Point>]) -> impl Iterator<Item = (Point, Point)> + Clone + '_ {
    loops.iter().flat_map(|line| {
        line.iter()
            .copied()
            .zip(line.iter().copied().cycle().skip(1))
            .filter(|(a, b)| a != b)
    })
}
