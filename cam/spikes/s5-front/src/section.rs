//! Planar interchange format shared by the baseline dump and future planners.
//! Coordinates are signed chart millimetres. Every point after the first tags
//! the chord from the previous point with its move kind. The first is an anchor.

use serde::{Deserialize, Serialize};

pub type Point = [f64; 2];
pub type Polylines = Vec<Vec<Point>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum MoveKind {
    Rapid,
    Lead,
    Plunge,
    Ramp,
    Cut,
    WallContour,
    Link,
    /// Fed straight down through air the tool has cleared, at the travel
    /// feed. It stops short of the floor: the last of the drop is a Link.
    Descent,
    Retract,
}

impl MoveKind {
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

/// Closed rings use nonzero winding, with CCW exterior rings and CW holes.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Section {
    pub stock_polylines: Polylines,
    pub removable_polylines: Polylines,
    pub centre_domain_polylines: Polylines,
    pub wall_offset_polylines: Polylines,
    pub protected_polylines: Polylines,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Level {
    pub level: usize,
    pub top: f64,
    pub depth: f64,
    pub tool_radius: f64,
    pub stepover: f64,
    pub max_engagement_rad: f64,
    /// Cut narrow straight strips with trochoidal loops.
    #[serde(default = "on")]
    pub trochoid: bool,
    pub section: Section,
}

fn on() -> bool {
    true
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
        let section = &self.section;
        let regions = [
            &section.stock_polylines,
            &section.removable_polylines,
            &section.centre_domain_polylines,
            &section.wall_offset_polylines,
            &section.protected_polylines,
        ];
        if regions.into_iter().flatten().any(|points| {
            points.len() < 3 || points.iter().flatten().any(|value| !value.is_finite())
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

/// Feeds and blank extent of the operation being planned, in its chart.
#[derive(Clone, Copy)]
pub struct PostedModel {
    pub cut_feed_mm_min: f64,
    pub entry_feed_mm_min: f64,
    /// Feed for helical and ramped descents.
    pub ramp_feed_mm_min: f64,
    pub flute_length_mm: f64,
    pub blank_min: [f64; 3],
    pub blank_max: [f64; 3],
}

/// Height kept above a plane that travel crosses, mm.
pub(crate) const LINK_MARGIN: f64 = 0.05;

/// A helical descent into a closed pocket, made before pass `before_pass`.
pub(crate) struct HelixEntry {
    pub(crate) before_pass: usize,
    /// One counterclockwise turn, closed by repeating the first point.
    pub(crate) orbit: Vec<Point>,
}

/// Stock a level leaves, with the reason.
pub(crate) struct LevelGap {
    pub(crate) reason: chipwise_cam::engine::AdaptiveGapReason,
    pub(crate) area_mm2: f64,
    /// Rings in the level chart, with holes wound in the opposite direction.
    pub(crate) rings: Vec<Vec<[f64; 2]>>,
    pub(crate) depth: f64,
}

pub(crate) struct LevelPass {
    pub(crate) points: Vec<Point>,
    /// Only this version can be split if a cut is refused.
    pub(crate) plain: Option<Vec<Point>>,
}

impl From<Vec<Point>> for LevelPass {
    fn from(points: Vec<Point>) -> Self {
        Self {
            points,
            plain: None,
        }
    }
}

/// One level as the planner proposes it. The judge decides every move.
pub struct LevelPlan {
    /// The ordered cutting passes, as chart points.
    pub(crate) passes: Vec<LevelPass>,
    pub(crate) entries: Vec<HelixEntry>,
    /// For each pass, the floor route the planner proposes to its start.
    pub(crate) proposed: Vec<Option<Vec<Point>>>,
    /// Centre domain checked for a cutting arrival on a taper wall.
    pub(crate) wall_domain: Option<Polylines>,
    pub(crate) gaps: Vec<LevelGap>,
}

/// Area enclosed by nonzero-filled rings, holes wound opposite, in mm².
pub(crate) fn area(rings: &[Vec<Point>]) -> f64 {
    rings
        .iter()
        .map(|ring| {
            let n = ring.len();
            0.5 * (0..n)
                .map(|i| ring[i][0] * ring[(i + 1) % n][1] - ring[(i + 1) % n][0] * ring[i][1])
                .sum::<f64>()
        })
        .sum::<f64>()
        .abs()
}
