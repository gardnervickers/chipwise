//! Planar roughing levels and the cuts proposed for audit.
//! Coordinates are signed chart millimetres. Every point after the first tags
//! the leg from the previous point with its move kind. The first is an anchor.

use serde::Serialize;

pub type Point = [f64; 2];
pub type Polylines = Vec<Vec<Point>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum MoveKind {
    Rapid,
    Ramp,
    Cut,
    /// The unloaded middle of a same-depth return, subject to the live audit.
    StayDown,
    /// Lateral feed after lifting, below the certified rapid plane.
    Crossing,
    /// Fed straight down through air the tool has cleared, stopping short
    /// of the floor. The final approach uses the plunge feed.
    Descent,
    Landing,
    Retract,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct PathPoint {
    pub x: f64,
    pub y: f64,
    pub z_chart_depth: f64,
    pub kind: MoveKind,
    /// Chart centre of the arriving CCW ramp leg, in its start plane.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub centre: Option<Point>,
}

impl PathPoint {
    pub fn xy(self) -> Point {
        [self.x, self.y]
    }
}

/// Closed rings use nonzero winding, with CCW exterior rings and CW holes.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Section {
    pub stock_polylines: Polylines,
    pub removable_polylines: Polylines,
    pub centre_domain_polylines: Polylines,
    pub wall_offset_polylines: Polylines,
    pub protected_polylines: Polylines,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Level {
    pub level: usize,
    pub top: f64,
    pub depth: f64,
    pub tool_radius: f64,
    pub stepover: f64,
    pub max_engagement_rad: f64,
    pub section: Section,
}

impl Level {
    pub fn stepdown(&self) -> f64 {
        self.top - self.depth
    }

    pub fn validate(&self) -> Result<(), &'static str> {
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
        Ok(())
    }
}

/// Feeds and blank extent of the operation being planned, in its chart.
#[derive(Clone, Copy)]
pub struct PostedModel {
    pub feeds: chipwise_camcore::pipeline::MoveFeeds,
    pub flute_length_mm: f64,
    pub blank_max: [f64; 3],
}

/// Height kept above a plane that travel crosses, mm.
pub(crate) const LINK_MARGIN: f64 = 0.05;

/// A helical descent into a closed pocket, made before pass `before_pass`.
#[derive(Clone)]
pub(crate) struct HelixEntry {
    pub(crate) before_pass: usize,
    /// One counterclockwise turn, closed by repeating the first point.
    pub(crate) orbit: Vec<Point>,
    /// Source circle if both the circle and the chord fallback fit.
    pub(crate) circle: Option<chipwise_adaptive::Circle>,
}

/// Stock a level leaves, with the reason.
#[derive(Clone)]
pub(crate) struct LevelGap {
    pub(crate) reason: chipwise_cam::engine::AdaptiveGapReason,
    pub(crate) area_mm2: f64,
    /// Rings in the level chart, with holes wound in the opposite direction.
    pub(crate) rings: Vec<Vec<[f64; 2]>>,
    pub(crate) depth: f64,
}

/// One level as the planner proposes it. The judge decides every move.
#[derive(Clone)]
pub struct LevelPlan {
    /// The ordered cutting passes, as chart points.
    pub(crate) passes: Polylines,
    /// Optional short first cutting strokes, keyed by the original pass.
    pub(crate) lead_ins: Polylines,
    pub(crate) entries: Vec<HelixEntry>,
    /// For each pass, the floor route the planner proposes to its start.
    pub(crate) proposed: Vec<Option<Vec<Point>>>,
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
