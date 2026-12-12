use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use super::PieceLinkReport;

use chipwise_geom::{Point3, Unit3};
use chipwise_toolpath::Clearance;
use serde::{Deserialize, Serialize};

/// Scheduling preference subject to depth overlap and same-pass precedence.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderingMode {
    /// Preserve input order wherever precedence permits.
    #[default]
    AsGiven,
    /// Preserve the strategy's sequence when it prepares material entry.
    /// Otherwise use the standard precedence rules for the supplied order.
    AsPrepared,
    /// Choose nearby ready pieces and improve their order with bounded local search.
    ShortestLink,
    /// Finish each chart level before descending to the next.
    ByDepth,
    /// Finish each connected chart region through all depths.
    ByRegion,
    /// Prefer pieces nearest the centroid of their region.
    InsideOut,
    /// Prefer pieces farthest from the centroid of their region.
    OutsideIn,
}

/// Balance the azimuth turns of closed, reversible cutting passes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindingBalance {
    /// Part-frame direction used to measure tool-axis azimuth.
    pub axis: Unit3,
}

/// Stock snapshot used to certify cutting moves and their connections.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockLinking {
    /// Replay batches and certify against the remaining stock.
    #[default]
    Rolling,
    /// Certify against the incoming stock throughout this operation.
    Incoming,
}

/// Engagement limits for fixed-axis finishing against the chosen stock snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinishStockLimits {
    /// Maximum material height over the programmed tip.
    pub max_depth_mm: f64,
    /// Thin axial skin allowed across the tool width, including the first track.
    pub skin_mm: f64,
    /// Maximum lateral immersion above the skin, normally the finishing stepover.
    pub max_width_mm: f64,
}

/// Records a refused entry in a prefix of an incoming-stock plan.
#[derive(Clone, Debug, Default)]
pub struct EntryProbe(Arc<AtomicBool>);

impl EntryProbe {
    /// Whether the full operation would encounter a refused entry.
    pub fn refused(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub(super) fn refuse(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl PartialEq for EntryProbe {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Receives the per-piece lead choices of the last accepted plan, so a
/// caller that links through [`Linker`](crate::pipeline::Linker) can still
/// say which leads were shortened or replaced.
#[derive(Clone, Debug, Default)]
pub struct LeadLog(Arc<Mutex<Vec<PieceLinkReport>>>);

impl LeadLog {
    /// The choices of the last accepted plan, in execution order.
    pub fn pieces(&self) -> Vec<PieceLinkReport> {
        self.0
            .lock()
            .map(|pieces| pieces.clone())
            .unwrap_or_default()
    }

    pub(super) fn record(&self, pieces: &[PieceLinkReport]) {
        if let Ok(mut log) = self.0.lock() {
            *log = pieces.to_vec();
        }
    }
}

impl PartialEq for LeadLog {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// How the linker chooses the way from one piece to the next, among the
/// ways its checks find clear. Full retraction is
/// [`LinkOptions::full_retract_between_pieces`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Between {
    /// The way estimated quickest: staying down, a minimum lift over the
    /// stock, or a retract to the clearance surface.
    #[default]
    Quickest,
    /// The lowest way: staying down, then a minimum lift, then a retract,
    /// whatever each takes.
    StayLow,
}

/// Shape of a fed stay-down connector.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiftProfile {
    /// Axial lift followed by a straight transfer and axial descent.
    #[default]
    LiftLineDrop,
    /// A circular arch over the straight connector in the local travel plane.
    Arc,
}

/// Clearance geometry selection.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ClearanceChoice {
    /// Infer a plane, cylinder or sphere from the chart, axes and enclosure.
    #[default]
    Auto,
    /// Use the given part-frame geometry as the minimum clearance surface.
    Explicit(Clearance),
}

/// Side of a horizontal lead in the directed tool frame.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadSide {
    /// Try the contact-normal side first when known, then the other side.
    #[default]
    Auto,
    /// Left seen from the spindle looking down the axis.
    Left,
    /// Right seen from the spindle looking down the axis.
    Right,
}

/// A lead built from up to three parts, listed from the cut outward: a
/// horizontal arc tangent to the cut, a straight segment and a vertical arc.
/// A zero size leaves its part out. Sizes are in mm and angles in radians.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeadShape {
    /// Radius of the horizontal arc on the clear side.
    pub radius: f64,
    /// Angle the horizontal arc turns through, up to a half circle.
    pub sweep: f64,
    /// Length of the straight segment on the outer end of the arc. Without
    /// an arc it starts at the cut endpoint.
    pub line_length: f64,
    /// Run the straight segment square to the arc end, away from the arc
    /// centre, instead of along its tangent. Without an arc it runs square
    /// to the cut on the clear side.
    pub perpendicular: bool,
    /// Radius of a quarter arc in the plane of the tool axis on the outer
    /// end, so the tool reaches depth away from the cut.
    pub vertical_radius: f64,
}

/// A lead candidate. All sizes are in mm and all angles in radians.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum LeadStyle {
    /// Tangent quarter-circle with the specified radius.
    TangentArc {
        /// Nominal radius.
        radius: f64,
        /// Use the tangent/axis plane with the lead endpoint above the cut.
        vertical: bool,
    },
    /// Horizontal tangent quarter-circle with a line extending its outer tangent.
    TangentArcWithLine {
        /// Nominal arc radius.
        radius: f64,
        /// Nominal length of the outer straight segment.
        length: f64,
    },
    /// Tip line continuing the cut tangent.
    TangentLine {
        /// Nominal length.
        length: f64,
    },
    /// Tip line perpendicular to tangent and tool axis.
    PerpendicularLine {
        /// Nominal length.
        length: f64,
    },
    /// Line in the tangent/axis plane.
    Ramp {
        /// Horizontal run.
        length: f64,
        /// Positive incline from the local tangent plane.
        angle: f64,
    },
    /// One tangential revolution rising away from the cut.
    Helix {
        /// Helix radius.
        radius: f64,
        /// Positive axial pitch per turn.
        pitch: f64,
    },
    /// Arc, line and vertical arc in one lead.
    Shape(LeadShape),
    /// Use the cut endpoint directly.
    None,
}

/// A material-entry candidate, attempted in the supplied sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum EntryStyle {
    /// Helix from the access height to the start pose.
    Helix {
        /// Helix radius divided by tool diameter.
        radius_fraction: f64,
        /// Maximum descent angle.
        ramp_angle: f64,
    },
    /// Ramp over the initial straight run of the resolved piece.
    RampAlongPass {
        /// Maximum descent angle.
        ramp_angle: f64,
    },
    /// Descend along the forward tangent on a runway before the start of the pass.
    RampBeforePass {
        /// Maximum descent angle.
        ramp_angle: f64,
    },
    /// Ramp back and forth over the first segment.
    RampZigzag {
        /// Maximum descent angle.
        ramp_angle: f64,
    },
    /// Descend by following the checked planar cut in alternating directions.
    RampFollowingPass {
        /// Maximum descent angle.
        ramp_angle: f64,
    },
    /// Extend backward along the pass into air before cutting the approach.
    FromOutsideStock {
        /// Maximum backward extension.
        max_distance: f64,
    },
    /// Approach through one of the supplied opening centers at depth.
    Predrilled {
        /// Part-frame points at the finished depth of each opening.
        points: Vec<Point3>,
    },
    /// Axially enter material with a plunge-capable cutter.
    Plunge,
}

/// Shared linking parameters. Missing fields take the defaults documented here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LinkOptions {
    /// Stock policy for this operation. Default is rolling replay.
    pub stock_linking: StockLinking,
    /// Refuse cuts that exceed the configured engagement limits. Rolling
    /// stock certifies each pass against the preceding replay.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish_stock: Option<FinishStockLimits>,
    /// Measure wall finish stock by radial thickness from the cutter rim.
    /// The axial limit applies within the remaining inner disc of the cutter.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub finish_wall_stock: bool,
    /// Use local swept-band exclusion when supported by the current stock
    /// snapshot. Inconclusive bounds decline the candidate.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub local_stock_clearance: bool,
    /// Check entries in an initial prefix without returning motion. Use with
    /// incoming stock and a fixed-axis pattern sorted by descending depth
    /// and increasing pass ID throughout the full operation.
    #[serde(skip)]
    pub entry_probe: Option<EntryProbe>,
    /// Record the accepted lead choices here. It changes no decision.
    #[serde(skip)]
    pub lead_log: Option<LeadLog>,
    /// Keep the linker's decisions that depend on the operation feeds.
    #[serde(skip)]
    pub timing_log: Option<super::TimingLog>,
    /// Piece scheduling preference. Default is AsGiven.
    pub ordering: OrderingMode,
    /// Permit reversal of eligible passes when either milling direction is allowed. Default is false.
    pub allow_reverse: bool,
    /// Balance closed rings in scheduled order when reversal is permitted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub winding_balance: Option<WindingBalance>,
    /// Lead-in styles, in priority order. Default is no lateral lead.
    pub lead_in: Vec<LeadStyle>,
    /// Lead-out styles, in priority order. Default is no lateral lead.
    pub lead_out: Vec<LeadStyle>,
    /// Prefer checked connections at cut endpoints and nearby air-entry stations.
    /// Uncompensated passes that allow bare endpoints try those before lateral leads.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub prefer_local_link: bool,
    /// Preferred side for horizontal lead motion. Default is automatic.
    pub lead_side: LeadSide,
    /// Require a lateral lead on intact ends of a pass. Ends trimmed at a
    /// fixture or collision may use a checked axial approach or departure.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub require_lateral_leads: bool,
    /// Permit a lead's cutting surfaces to enter stock. Its outer endpoint
    /// must be in air, and the entire lead still clears the part, fixtures,
    /// and non-cutting tool surfaces. Default is false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cutting_leads: bool,
    /// Solid-stock entries. Default is a 0.6-diameter helix at 3°, then
    /// a straight ramp, a zigzag ramp, an outside entry up to 20 mm and a
    /// plunge if the tool is a drill.
    pub entry: Vec<EntryStyle>,
    /// Longest stay-down transfer in mm. Default is none: how long a
    /// stay-down may be is left to [`Self::between`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_stay_down_distance: Option<f64>,
    /// How the way between pieces is chosen when it is not a full retract.
    #[serde(skip_serializing_if = "is_default")]
    pub between: Between,
    /// Height of the local lift in mm. Default is 1.
    pub min_lift_height: f64,
    /// Gap between a minimum-lift transfer and the stock top under its
    /// endpoints, in mm, beyond the stock margin. A transfer that only
    /// reaches the stock top can rub a finished top face. Default is 0.
    pub min_lift_stock_gap: f64,
    /// Try a tangent-matched fed spline between consecutive pieces at the same
    /// tool orientation. An unavailable or uncleared spline leaves the other
    /// connector choices available. Default is false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spline_stay_down: bool,
    /// Stay-down tip profile. Default is lift/line/drop.
    pub lift_profile: LiftProfile,
    /// Join consecutive rows running out into air at their common depth.
    /// Automatic considers a straight link only outside the stock and
    /// obstacle enclosures. Stay low can also try a swept stock check.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exterior_row_links: bool,
    /// Maximum direct fed link length in mm. Default is 2.
    pub direct_link_max_length: f64,
    /// Widest band of stock in mm, measured in from the cutter's rim, that
    /// a straight fed drop onto the start of a pass may shave on its way
    /// down, as beside a wall that still carries its finishing allowance.
    /// The cutter inside that band must be proved clear of stock down to
    /// the skin over the start. Default is 0, which never drops this way.
    #[serde(skip_serializing_if = "is_zero")]
    pub drop_beside_stock_rim: f64,
    /// Longest step in mm that may be cut straight from the end of one
    /// piece to the start of the next, as between rows that cut both ways.
    /// Its flutes may meet stock; a longer or blocked step is linked
    /// through air. Default is 0, which never cuts a step.
    #[serde(skip_serializing_if = "is_zero")]
    pub cutting_step_max_length: f64,
    /// Require a transfer on the retract surface between pieces, bypassing
    /// direct links, stay-down links and local lifts. Default is false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub full_retract_between_pieces: bool,
    /// Skip the automatic back-and-forth ramp on a fixture-trimmed path.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disable_fixture_ramps: bool,
    /// Omit a piece with no certified entry. All pieces must use incoming
    /// stock, so a later piece cannot depend on material the omission leaves.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub allow_partial_coverage: bool,
    /// Leave out a piece that cannot be entered, linked or cleared, after
    /// any retry against the stock its accepted predecessors leave, and
    /// record where it starts with a [`LEFT_OUT_NOTE`](super::LEFT_OUT_NOTE)
    /// comment. Later pieces are still checked against the material the
    /// omission leaves. When every piece is left out, linking refuses with
    /// the first, whose `left_out` lists them all. Default is false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_unlinkable: bool,
    /// Clearance surface selection. Default is automatic.
    pub clearance: ClearanceChoice,
    /// Point on the minimum transfer plane for automatic fixed-axis links.
    /// Its projection onto the tool axis is the minimum height for full
    /// approach, transfer and retract, including the retract separation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_transfer_plane_point: Option<Point3>,
    /// Point on the lowest plane the retract surface may lie under, as over
    /// blocks the user placed above the stock. Unlike the minimum transfer
    /// plane, it leaves lower transfers wherever they are proved clear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retract_floor_point: Option<Point3>,
    /// Point on the lowest plane fixed-axis hole cycles move between holes
    /// at. A move between holes whose R plane is below it goes by the
    /// cycles' initial plane instead. Unlike the minimum transfer plane it
    /// works with an explicit clearance, which is that initial plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle_transfer_floor_point: Option<Point3>,
    /// Minimum gap from the support envelope in mm. Default is 2.
    pub safe_distance: f64,
    /// Additional separation when withdrawing to the clearance surface. Default is 3 mm.
    pub retract_distance: f64,
    /// Axis angle above which a connector requires a reposition. Default is 10°.
    pub reposition_axis_change: f64,
    /// Clearance to uncut stock in mm. The default of 0.4 is twice the roughing planner pitch.
    pub stock_margin: f64,
    /// Permit lateral rapids within the original stock bound when the stock
    /// is proved clear, and search the stock sweep for the height where an
    /// axial move changes between rapid and feed. Default is false: axial
    /// moves take that height from the live stock under the tool.
    pub allow_rapids_inside_stock_bound: bool,
    /// Use rapid for certified air moves and consider an air transfer for
    /// long retraces between previously cut flat-tool stations.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rapid_air_links: bool,
    /// Travel feed in mm/min for linked motions whose complete tool sweep
    /// clears the incoming stock by the travel margin. Default is the link feed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub air_feed_mm_min: Option<f64>,
    /// Time transfers with exact corners when the post overrides the
    /// controller's default blending on links.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exact_link_corners: bool,
    /// Periodically withdraw from deep enclosed flat-tool roughing cuts.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub chip_clearance: bool,
    /// Rejoin the pieces of a prepared-entry pass that resolution split at a
    /// contact transition or an uncertified contact interval, with a fed cut
    /// up to the stay-down distance, keeping the tool down. The join is
    /// checked against the part, fixtures and holder; the pass's own earlier
    /// cuts account for the stock. Default is false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub join_contact_transitions: bool,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

impl Default for LinkOptions {
    fn default() -> Self {
        let ramp_angle = 3.0_f64.to_radians();
        Self {
            stock_linking: StockLinking::Rolling,
            finish_stock: None,
            finish_wall_stock: false,
            local_stock_clearance: false,
            entry_probe: None,
            lead_log: None,
            timing_log: None,
            ordering: OrderingMode::AsGiven,
            allow_reverse: false,
            winding_balance: None,
            lead_in: vec![LeadStyle::None],
            lead_out: vec![LeadStyle::None],
            prefer_local_link: false,
            lead_side: LeadSide::Auto,
            require_lateral_leads: false,
            cutting_leads: false,
            entry: vec![
                EntryStyle::Helix {
                    radius_fraction: 0.6,
                    ramp_angle,
                },
                EntryStyle::RampAlongPass { ramp_angle },
                EntryStyle::RampZigzag { ramp_angle },
                EntryStyle::FromOutsideStock { max_distance: 20.0 },
                EntryStyle::Plunge,
            ],
            max_stay_down_distance: None,
            between: Between::Quickest,
            min_lift_height: 1.0,
            min_lift_stock_gap: 0.0,
            spline_stay_down: false,
            lift_profile: LiftProfile::LiftLineDrop,
            exterior_row_links: false,
            direct_link_max_length: 2.0,
            drop_beside_stock_rim: 0.0,
            cutting_step_max_length: 0.0,
            full_retract_between_pieces: false,
            disable_fixture_ramps: false,
            allow_partial_coverage: false,
            skip_unlinkable: false,
            clearance: ClearanceChoice::Auto,
            minimum_transfer_plane_point: None,
            retract_floor_point: None,
            cycle_transfer_floor_point: None,
            safe_distance: 2.0,
            retract_distance: 3.0,
            reposition_axis_change: 10.0_f64.to_radians(),
            stock_margin: 0.4,
            allow_rapids_inside_stock_bound: false,
            rapid_air_links: false,
            air_feed_mm_min: None,
            exact_link_corners: false,
            chip_clearance: false,
            join_contact_transitions: false,
        }
    }
}

impl LinkOptions {
    /// Longest stay-down transfer, in mm.
    pub(super) fn stay_down_reach(&self) -> f64 {
        self.max_stay_down_distance.unwrap_or(f64::INFINITY)
    }

    pub(super) fn valid(&self) -> bool {
        let positive = |v: f64| v.is_finite() && v > 0.0;
        let nonnegative = |v: f64| v.is_finite() && v >= 0.0;
        let angle = |v: f64| positive(v) && v < std::f64::consts::FRAC_PI_2;
        [
            self.max_stay_down_distance.unwrap_or(0.0),
            self.direct_link_max_length,
            self.cutting_step_max_length,
            self.drop_beside_stock_rim,
            self.safe_distance,
            self.retract_distance,
            self.stock_margin,
        ]
        .into_iter()
        .all(nonnegative)
            && self
                .minimum_transfer_plane_point
                .is_none_or(|point| point.is_finite() && self.clearance == ClearanceChoice::Auto)
            && self
                .retract_floor_point
                .is_none_or(|point| point.is_finite() && self.clearance == ClearanceChoice::Auto)
            && self.cycle_transfer_floor_point.is_none_or(|point| point.is_finite())
            && (!self.allow_partial_coverage || self.stock_linking == StockLinking::Incoming)
            && (!self.finish_wall_stock || self.finish_stock.is_some())
            && (!self.require_lateral_leads
                || [&self.lead_in, &self.lead_out].into_iter().all(|styles| {
                    styles
                        .first()
                        .is_some_and(|style| *style != LeadStyle::None)
                }))
            && self.finish_stock.is_none_or(|limit| {
                (self.stock_linking == StockLinking::Incoming
                    || self.finish_wall_stock
                    || self.ordering == OrderingMode::AsPrepared)
                    && nonnegative(limit.skin_mm)
                    && (positive(limit.max_depth_mm)
                        || (self.finish_wall_stock && limit.max_depth_mm == 0.0))
                    && limit.skin_mm <= limit.max_depth_mm
                    && positive(limit.max_width_mm)
            })
            && self.air_feed_mm_min.is_none_or(positive)
            && positive(self.min_lift_height)
            && nonnegative(self.min_lift_stock_gap)
            && nonnegative(self.reposition_axis_change)
            && self.reposition_axis_change < std::f64::consts::PI
            && self
                .lead_in
                .iter()
                .chain(&self.lead_out)
                .all(|style| match *style {
                    LeadStyle::TangentArc { radius, .. } => positive(radius),
                    LeadStyle::TangentArcWithLine { radius, length } => {
                        positive(radius) && positive(length)
                    }
                    LeadStyle::TangentLine { length } | LeadStyle::PerpendicularLine { length } => {
                        positive(length)
                    }
                    LeadStyle::Ramp { length, angle: a } => positive(length) && angle(a),
                    LeadStyle::Helix { radius, pitch } => positive(radius) && positive(pitch),
                    LeadStyle::Shape(shape) => {
                        [shape.radius, shape.line_length, shape.vertical_radius]
                            .into_iter()
                            .all(nonnegative)
                            && (positive(shape.radius) || positive(shape.line_length))
                            && (shape.radius == 0.0
                                || (positive(shape.sweep) && shape.sweep <= std::f64::consts::PI))
                    }
                    LeadStyle::None => true,
                })
            && self.entry.iter().all(|style| match style {
                EntryStyle::Helix {
                    radius_fraction,
                    ramp_angle,
                } => positive(*radius_fraction) && angle(*ramp_angle),
                EntryStyle::RampAlongPass { ramp_angle }
                | EntryStyle::RampBeforePass { ramp_angle }
                | EntryStyle::RampZigzag { ramp_angle }
                | EntryStyle::RampFollowingPass { ramp_angle } => angle(*ramp_angle),
                EntryStyle::FromOutsideStock { max_distance } => positive(*max_distance),
                EntryStyle::Predrilled { points } => points.iter().all(|p| p.is_finite()),
                EntryStyle::Plunge => true,
            })
    }
}
