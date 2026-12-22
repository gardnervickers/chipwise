use std::{
    f64::consts::{FRAC_PI_2, PI},
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use super::PieceLinkReport;

use chipwise_geom::{Point3, Unit3};
use chipwise_toolpath::Clearance;
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{self, MapAccess, SeqAccess, Visitor},
    ser::SerializeStruct,
};

/// Scheduling preference subject to depth overlap and pass precedence.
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
    /// Across one level of independent, alternating surface strokes, join
    /// neighbours into sweeps and visit nearby sweeps first. Clipped portions
    /// of a guide can be machined independently. With `allow_reverse`,
    /// incomplete linear sweeps may also be entered from the other end.
    /// Other work retains the normal shortest-link precedence rules.
    ContinuousRows,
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
    /// Use the last proved stock until it blocks a cut or connection. Replay
    /// the accepted prefix and retry the same scheduled piece before refusing.
    OnDemand,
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
/// [`TransferOptions::full_retract_between_pieces`].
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
    /// Roll onto or away from the true 3D tangent. The local surface
    /// normal and spindle axis define the available approach planes.
    SurfaceRoll {
        /// Nominal radius in mm.
        radius: f64,
    },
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
    /// Finishing limits cap the rise at the allowed depth plus tolerance.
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
    /// Descend through finishing stock along the cut or a pattern-supplied
    /// runway. The finishing stroke itself always keeps its direction.
    RampThroughSkin {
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

/// Shared linking parameters, grouped by purpose. Each group documents its
/// defaults.
///
/// Jobs and fingerprints see one flat struct named `LinkOptions`, keyed by
/// the table at the end of this module. Missing keys keep their defaults,
/// unknown or repeated keys are refused, and observers are never written.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LinkOptions {
    /// Which stock the linker certifies against, and how close it may go.
    pub stock: StockOptions,
    /// Order and direction of pieces, and which may be left out.
    pub schedule: ScheduleOptions,
    /// Lateral leads onto and off each pass.
    pub leads: LeadOptions,
    /// Ways into solid stock.
    pub entry: EntryOptions,
    /// Connections between pieces below the clearance surface.
    pub transfers: TransferOptions,
    /// Clearance surface and the retract heights around it.
    pub clearance: ClearanceOptions,
    /// Runtime entry probes and decision logs, excluded from the job format.
    pub runtime: LinkRuntime,
}

/// Stock snapshot, finishing engagement limits and stock clearance.
#[derive(Debug, Clone, PartialEq)]
pub struct StockOptions {
    /// Stock policy for this operation. Default is rolling replay.
    pub linking: StockLinking,
    /// Refuse cuts that exceed the configured engagement limits. Rolling
    /// stock certifies each pass against the preceding replay.
    pub finish: Option<FinishStockLimits>,
    /// Measure wall finish stock by radial thickness from the cutter rim.
    /// The axial limit applies within the remaining inner disc of the cutter.
    pub finish_wall: bool,
    /// Use local swept-band exclusion when supported by the current stock
    /// snapshot. Inconclusive bounds decline the candidate.
    pub local_clearance: bool,
    /// Clearance to uncut stock in mm. The default of 0.4 is twice the roughing planner pitch.
    pub margin: f64,
    /// Permit lateral rapids within the original stock bound when the stock
    /// is proved clear, and search the stock sweep for the height where an
    /// axial move changes between rapid and feed. Default is false: axial
    /// moves take that height from the live stock under the tool.
    pub allow_rapids_inside_stock_bound: bool,
}

impl Default for StockOptions {
    fn default() -> Self {
        Self {
            linking: StockLinking::Rolling,
            finish: None,
            finish_wall: false,
            local_clearance: false,
            margin: 0.4,
            allow_rapids_inside_stock_bound: false,
        }
    }
}

impl StockOptions {
    fn valid(&self, ordering: OrderingMode) -> bool {
        nonnegative(self.margin)
            && (!self.finish_wall || self.finish.is_some())
            && self.finish.is_none_or(|limit| {
                (self.linking != StockLinking::Rolling
                    || self.finish_wall
                    || ordering == OrderingMode::AsPrepared)
                    && nonnegative(limit.skin_mm)
                    && (positive(limit.max_depth_mm)
                        || (self.finish_wall && limit.max_depth_mm == 0.0))
                    && limit.skin_mm <= limit.max_depth_mm
                    && positive(limit.max_width_mm)
            })
    }
}

/// Piece order and direction, and which pieces may be left out.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ScheduleOptions {
    /// Piece scheduling preference. Default is AsGiven.
    pub ordering: OrderingMode,
    /// Desired first contact in part coordinates. Never overrides precedence or coverage.
    pub preferred_start: Option<chipwise_geom::Point3>,
    /// Desired last contact in part coordinates, subject to the same constraints.
    pub preferred_end: Option<chipwise_geom::Point3>,
    /// Permit reversal of eligible passes when either milling direction is allowed. Default is false.
    pub allow_reverse: bool,
    /// The starts of independent closed cuts are automatic. The linker may
    /// move the start along a cut to improve its approach and departure.
    /// Leave off for picked starts, tabs and other position-dependent work.
    pub allow_reseam: bool,
    /// Balance closed rings in scheduled order when reversal is permitted.
    pub winding_balance: Option<WindingBalance>,
    /// Omit a piece with no certified entry. All pieces must use incoming
    /// stock, so a later piece cannot depend on material the omission leaves.
    pub allow_partial_coverage: bool,
    /// Leave out a piece that cannot be entered, linked or cleared, after
    /// any retry against the stock its accepted predecessors leave, and
    /// report it as an [`OmittedCut`](crate::pipeline::OmittedCut) of the
    /// linked path. Later pieces are still checked against the material the
    /// omission leaves. When every piece is left out, linking refuses with
    /// the first, whose `left_out` lists them all. Default is false.
    pub skip_unlinkable: bool,
}

impl ScheduleOptions {
    fn valid(&self, linking: StockLinking) -> bool {
        (!self.allow_partial_coverage || linking == StockLinking::Incoming)
            && [self.preferred_start, self.preferred_end]
                .into_iter()
                .flatten()
                .all(|p| p.is_finite())
    }
}

/// Lateral leads onto and off each pass.
#[derive(Debug, Clone, PartialEq)]
pub struct LeadOptions {
    /// Lead-in styles, in priority order. Default is no lateral lead.
    pub inbound: Vec<LeadStyle>,
    /// Lead-out styles, in priority order. Default is no lateral lead.
    pub outbound: Vec<LeadStyle>,
    /// Preferred side for horizontal lead motion. Default is automatic.
    pub side: LeadSide,
    /// Require a lateral lead on intact ends of a pass. Ends trimmed at a
    /// fixture or collision may use a checked axial approach or departure.
    pub require_lateral: bool,
    /// Permit a lead's cutting surfaces to enter stock. Its outer endpoint
    /// must be in air, and the entire lead still clears the part, fixtures,
    /// and non-cutting tool surfaces. Default is false.
    pub cutting: bool,
    /// Apply leads only where a checked, direct continuation cannot join
    /// two cuts. Keep the incoming stock unchanged during these trials.
    pub at_run_ends: bool,
}

impl Default for LeadOptions {
    fn default() -> Self {
        Self {
            inbound: vec![LeadStyle::None],
            outbound: vec![LeadStyle::None],
            side: LeadSide::Auto,
            require_lateral: false,
            cutting: false,
            at_run_ends: false,
        }
    }
}

impl LeadOptions {
    fn valid(&self) -> bool {
        (!self.require_lateral
            || [&self.inbound, &self.outbound].into_iter().all(|styles| {
                styles
                    .first()
                    .is_some_and(|style| *style != LeadStyle::None)
            }))
            && self
                .inbound
                .iter()
                .chain(&self.outbound)
                .all(|style| match *style {
                    LeadStyle::SurfaceRoll { radius } | LeadStyle::TangentArc { radius, .. } => {
                        positive(radius)
                    }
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
                            && (shape.radius == 0.0 || (positive(shape.sweep) && shape.sweep <= PI))
                    }
                    LeadStyle::None => true,
                })
    }
}

/// Ways into solid stock.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryOptions {
    /// Solid-stock entries. Default is a 0.6-diameter helix at 3°, then
    /// a straight ramp, a zigzag ramp, an outside entry up to 20 mm and a
    /// plunge if the tool is a drill.
    pub styles: Vec<EntryStyle>,
    /// Probe shorter ramps over a stroke and shorter helices. The usual
    /// clear approach and complete cutting sweep are still required.
    pub local_ramp_starts: bool,
    /// Skip the automatic back-and-forth ramp on a fixture-trimmed path.
    pub disable_fixture_ramps: bool,
}

impl Default for EntryOptions {
    fn default() -> Self {
        let ramp_angle = 3.0_f64.to_radians();
        Self {
            styles: vec![
                EntryStyle::Helix {
                    radius_fraction: 0.6,
                    ramp_angle,
                },
                EntryStyle::RampAlongPass { ramp_angle },
                EntryStyle::RampZigzag { ramp_angle },
                EntryStyle::FromOutsideStock { max_distance: 20.0 },
                EntryStyle::Plunge,
            ],
            local_ramp_starts: false,
            disable_fixture_ramps: false,
        }
    }
}

impl EntryOptions {
    fn valid(&self) -> bool {
        self.styles.iter().all(|style| match style {
            EntryStyle::Helix {
                radius_fraction,
                ramp_angle,
            } => positive(*radius_fraction) && angle(*ramp_angle),
            EntryStyle::RampAlongPass { ramp_angle }
            | EntryStyle::RampBeforePass { ramp_angle }
            | EntryStyle::RampZigzag { ramp_angle }
            | EntryStyle::RampThroughSkin { ramp_angle }
            | EntryStyle::RampFollowingPass { ramp_angle } => angle(*ramp_angle),
            EntryStyle::FromOutsideStock { max_distance } => positive(*max_distance),
            EntryStyle::Predrilled { points } => points.iter().all(|p| p.is_finite()),
            EntryStyle::Plunge => true,
        })
    }
}

/// Connections between pieces that stay below the clearance surface, and
/// the feeds and timing of linked motion.
#[derive(Debug, Clone, PartialEq)]
pub struct TransferOptions {
    /// Prefer checked connections at cut endpoints and nearby air-entry stations.
    /// Uncompensated passes that allow bare endpoints try those before lateral leads.
    pub prefer_local_link: bool,
    /// Longest tip travel along a stay-down transfer in mm, including bends
    /// and short lifts. Stock-clearing minimum lifts and full retracts have
    /// their own clearance and entry checks. Default is none.
    pub max_stay_down_distance: Option<f64>,
    /// How the way between pieces is chosen when it is not a full retract.
    pub between: Between,
    /// Height of the local lift in mm. Default is 1.
    pub min_lift_height: f64,
    /// If a straight withdrawal is blocked, allow a rising feed back over
    /// the end of an open cut at up to this angle in radians. Default off.
    pub lift_back_angle: Option<f64>,
    /// Gap between a minimum-lift transfer and the stock top under its
    /// endpoints, in mm, beyond the stock margin. A transfer that only
    /// reaches the stock top can rub a finished top face. Default is 0.
    pub min_lift_stock_gap: f64,
    /// Try a tangent-matched fed spline between consecutive pieces at the same
    /// tool orientation. An unavailable or uncleared spline leaves the other
    /// connector choices available. Default is false.
    pub spline_stay_down: bool,
    /// Stay-down tip profile. Default is lift/line/drop.
    pub lift_profile: LiftProfile,
    /// Join consecutive rows running out into air at their common depth.
    /// Automatic considers a straight link only outside the stock and
    /// obstacle enclosures. Stay low can also try a swept stock check.
    pub exterior_row_links: bool,
    /// Maximum direct fed link length in mm. Default is 2.
    pub direct_link_max_length: f64,
    /// Widest band of stock in mm, measured in from the cutter's rim, that
    /// a straight fed drop onto the start of a pass may shave on its way
    /// down, as beside a wall that still carries its finishing allowance.
    /// The cutter inside that band must be proved clear of stock down to
    /// the skin over the start. Also permits a final fed drop through a
    /// proven floor skin when other approaches fail. Zero disables both.
    pub drop_beside_stock_rim: f64,
    /// For an automatic finishing drop beside stock, permit approaching the
    /// drop from inside a straight stroke, above its skin, at this maximum
    /// slope in radians. The original axial plunge through the skin remains.
    /// Requires a positive rim allowance. Default off.
    pub drop_approach_angle: Option<f64>,
    /// Longest step in mm that may be cut from the end of one
    /// piece to the start of the next, as between rows that cut both ways.
    /// Its flutes may meet stock; a longer or blocked step is linked
    /// through air. Default is 0, which never cuts a step.
    pub cutting_step_max_length: f64,
    /// Try a tangent return between opposed strokes. The turn itself must
    /// fit the cutting step. This many extra mm may be cut along one
    /// tangent to align staggered rows. The stay-down limit caps the
    /// whole connector. None (the default) keeps ordinary straight steps.
    pub row_turn_extension: Option<f64>,
    /// Require a transfer on the retract surface between pieces, bypassing
    /// direct links, stay-down links and local lifts. Default is false.
    pub full_retract_between_pieces: bool,
    /// Use rapid for certified air moves and consider an air transfer for
    /// long retraces between previously cut flat-tool stations.
    pub rapid_air_links: bool,
    /// Travel feed in mm/min for linked motions whose complete tool sweep
    /// clears the incoming stock by the travel margin. Default is the link feed.
    pub air_feed_mm_min: Option<f64>,
    /// Time transfers with exact corners when the post overrides the
    /// controller's default blending on links.
    pub exact_link_corners: bool,
    /// Periodically withdraw from deep enclosed flat-tool roughing cuts.
    pub chip_clearance: bool,
    /// Feed a join across consecutive contact breaks between adjacent cuts
    /// from one directed guide in the current resolution. Consecutive breaks
    /// may share an accepted pose with no cutting chord. An omitted cutting
    /// piece or rejected pose breaks the sequence. The join may cut stock.
    /// It checks the fixed scene and stays within the stay-down limit.
    /// Default is false.
    pub join_contact_transitions: bool,
}

impl Default for TransferOptions {
    fn default() -> Self {
        Self {
            prefer_local_link: false,
            max_stay_down_distance: None,
            between: Between::Quickest,
            min_lift_height: 1.0,
            lift_back_angle: None,
            min_lift_stock_gap: 0.0,
            spline_stay_down: false,
            lift_profile: LiftProfile::LiftLineDrop,
            exterior_row_links: false,
            direct_link_max_length: 2.0,
            drop_beside_stock_rim: 0.0,
            drop_approach_angle: None,
            cutting_step_max_length: 0.0,
            row_turn_extension: None,
            full_retract_between_pieces: false,
            rapid_air_links: false,
            air_feed_mm_min: None,
            exact_link_corners: false,
            chip_clearance: false,
            join_contact_transitions: false,
        }
    }
}

impl TransferOptions {
    fn valid(&self) -> bool {
        [
            self.max_stay_down_distance.unwrap_or(0.0),
            self.direct_link_max_length,
            self.cutting_step_max_length,
            self.row_turn_extension.unwrap_or(0.),
            self.drop_beside_stock_rim,
            self.min_lift_stock_gap,
        ]
        .into_iter()
        .all(nonnegative)
            && self.air_feed_mm_min.is_none_or(positive)
            && self.lift_back_angle.is_none_or(angle)
            && self.drop_approach_angle.is_none_or(angle)
            && positive(self.min_lift_height)
    }
}

/// Clearance surface and the retract heights around it.
#[derive(Debug, Clone, PartialEq)]
pub struct ClearanceOptions {
    /// Clearance surface selection. Default is automatic.
    pub surface: ClearanceChoice,
    /// Point on the minimum transfer plane for automatic fixed-axis links.
    /// Its projection onto the tool axis is the minimum height for full
    /// approach, transfer and retract, including the retract separation.
    pub minimum_transfer_plane_point: Option<Point3>,
    /// Point on the lowest plane the retract surface may lie under, as over
    /// blocks the user placed above the stock. Unlike the minimum transfer
    /// plane, it leaves lower transfers wherever they are proved clear.
    pub retract_floor_point: Option<Point3>,
    /// Point on the lowest plane fixed-axis hole cycles move between holes
    /// at. A move between holes whose R plane is below it goes by the
    /// cycles' initial plane instead. Unlike the minimum transfer plane it
    /// works with an explicit clearance, which is that initial plane.
    pub cycle_transfer_floor_point: Option<Point3>,
    /// Minimum gap from the support envelope in mm. Default is 2.
    pub safe_distance: f64,
    /// Additional separation when withdrawing to the clearance surface. Default is 3 mm.
    pub retract_distance: f64,
    /// Axis angle above which a connector requires a reposition. Default is 10°.
    pub reposition_axis_change: f64,
}

impl Default for ClearanceOptions {
    fn default() -> Self {
        Self {
            surface: ClearanceChoice::Auto,
            minimum_transfer_plane_point: None,
            retract_floor_point: None,
            cycle_transfer_floor_point: None,
            safe_distance: 2.0,
            retract_distance: 3.0,
            reposition_axis_change: 10.0_f64.to_radians(),
        }
    }
}

impl ClearanceOptions {
    fn valid(&self) -> bool {
        let automatic = |point: Point3| point.is_finite() && self.surface == ClearanceChoice::Auto;
        [self.safe_distance, self.retract_distance]
            .into_iter()
            .all(nonnegative)
            && self.minimum_transfer_plane_point.is_none_or(automatic)
            && self.retract_floor_point.is_none_or(automatic)
            && self
                .cycle_transfer_floor_point
                .is_none_or(|point| point.is_finite())
            && nonnegative(self.reposition_axis_change)
            && self.reposition_axis_change < PI
    }
}

/// Receipt for a possible alternate schedule. A separate planning attempt
/// still has to prove its links, coverage, and lowering.
#[doc(hidden)]
#[derive(Clone, Debug, Default)]
pub struct RouteReceipt(Arc<AtomicBool>);

impl PartialEq for RouteReceipt {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl RouteReceipt {
    pub fn offered(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
    pub(super) fn offer(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Runtime entry probes and decision logs. They are never serialized.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LinkRuntime {
    /// A separate, fully linked canonical alternative for a machine retry.
    /// Zero selects ordinary planning. Higher ranks can return the ordinary
    /// route when the bounded search has no further distinct witness.
    #[doc(hidden)]
    pub route_rank: usize,
    #[doc(hidden)]
    pub route_receipt: Option<RouteReceipt>,
    /// Check entries in an initial prefix without returning motion. Use with
    /// incoming stock and a fixed-axis pattern sorted by descending depth
    /// and increasing pass ID throughout the full operation.
    pub entry_probe: Option<EntryProbe>,
    /// Record the accepted lead choices here. It changes no decision.
    pub lead_log: Option<LeadLog>,
    /// Keep the linker's decisions that depend on the operation feeds.
    pub timing_log: Option<super::TimingLog>,
}

impl LinkOptions {
    /// Longest stay-down transfer, in mm.
    pub(super) fn stay_down_reach(&self) -> f64 {
        self.transfers
            .max_stay_down_distance
            .unwrap_or(f64::INFINITY)
    }

    /// Longest permitted cutting step after caps and required retracts.
    pub(super) fn cutting_step_reach(&self) -> f64 {
        if self.transfers.full_retract_between_pieces {
            return 0.;
        }
        self.transfers
            .cutting_step_max_length
            .min(self.stay_down_reach())
    }

    /// Broad-phase radius only. A longer chord is never a cutting step.
    pub(super) fn turn_reach(&self) -> f64 {
        let step = self.cutting_step_reach();
        if step == 0. {
            return 0.;
        }
        (step + self.transfers.row_turn_extension.unwrap_or(0.)).min(self.stay_down_reach())
    }

    pub(super) fn valid(&self) -> bool {
        self.stock.valid(self.schedule.ordering)
            && self.schedule.valid(self.stock.linking)
            && (!self.leads.at_run_ends
                || (self.stock.linking == StockLinking::Incoming
                    && !self.leads.require_lateral
                    && !self.transfers.prefer_local_link))
            && self.leads.valid()
            && self.entry.valid()
            && self.transfers.valid()
            && self.clearance.valid()
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn angle(value: f64) -> bool {
    positive(value) && value < FRAC_PI_2
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

/// Writes and reads [`LinkOptions`] as one flat struct named `LinkOptions`,
/// with the listed keys in the listed order, each optionally left out when
/// its predicate holds. This order and these names are the job format and
/// the fingerprint input; changing either changes every fingerprint.
macro_rules! flat_wire {
    (@len $value:expr) => {
        1
    };
    (@len $value:expr, $skip:path) => {
        usize::from(!$skip($value))
    };
    (@write $state:ident, $key:ident, $value:expr) => {
        $state.serialize_field(stringify!($key), $value)?
    };
    (@write $state:ident, $key:ident, $value:expr, $skip:path) => {
        if $skip($value) {
            $state.skip_field(stringify!($key))?
        } else {
            $state.serialize_field(stringify!($key), $value)?
        }
    };
    ($($key:ident: $group:ident.$field:ident $(if $skip:path)?,)+) => {
        const FIELDS: &[&str] = &[$(stringify!($key)),+];

        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy, Deserialize)]
        #[serde(field_identifier)]
        enum Field {
            $($key),+
        }

        impl Serialize for LinkOptions {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let len = 0 $(+ flat_wire!(@len &self.$group.$field $(, $skip)?))+;
                let mut state = serializer.serialize_struct("LinkOptions", len)?;
                $(flat_wire!(@write state, $key, &self.$group.$field $(, $skip)?);)+
                state.end()
            }
        }

        impl<'de> Deserialize<'de> for LinkOptions {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct Flat;

                impl<'de> Visitor<'de> for Flat {
                    type Value = LinkOptions;

                    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                        f.write_str("struct LinkOptions")
                    }

                    fn visit_seq<A: SeqAccess<'de>>(
                        self,
                        mut seq: A,
                    ) -> Result<LinkOptions, A::Error> {
                        let mut options = LinkOptions::default();
                        $(match seq.next_element()? {
                            Some(value) => options.$group.$field = value,
                            None => return Ok(options),
                        })+
                        Ok(options)
                    }

                    fn visit_map<A: MapAccess<'de>>(
                        self,
                        mut map: A,
                    ) -> Result<LinkOptions, A::Error> {
                        let mut options = LinkOptions::default();
                        let mut seen = [false; FIELDS.len()];
                        while let Some(field) = map.next_key::<Field>()? {
                            if std::mem::replace(&mut seen[field as usize], true) {
                                return Err(de::Error::duplicate_field(FIELDS[field as usize]));
                            }
                            match field {
                                $(Field::$key => options.$group.$field = map.next_value()?,)+
                            }
                        }
                        Ok(options)
                    }
                }

                deserializer.deserialize_struct("LinkOptions", FIELDS, Flat)
            }
        }
    };
}

flat_wire! {
    stock_linking: stock.linking,
    finish_stock: stock.finish if Option::is_none,
    finish_wall_stock: stock.finish_wall if std::ops::Not::not,
    local_stock_clearance: stock.local_clearance if std::ops::Not::not,
    ordering: schedule.ordering,
    allow_reverse: schedule.allow_reverse,
    allow_reseam: schedule.allow_reseam if std::ops::Not::not,
    winding_balance: schedule.winding_balance if Option::is_none,
    lead_in: leads.inbound,
    lead_out: leads.outbound,
    prefer_local_link: transfers.prefer_local_link if std::ops::Not::not,
    lead_side: leads.side,
    require_lateral_leads: leads.require_lateral if std::ops::Not::not,
    cutting_leads: leads.cutting if std::ops::Not::not,
    entry: entry.styles,
    local_ramp_starts: entry.local_ramp_starts if std::ops::Not::not,
    max_stay_down_distance: transfers.max_stay_down_distance if Option::is_none,
    between: transfers.between if is_default,
    min_lift_height: transfers.min_lift_height,
    min_lift_stock_gap: transfers.min_lift_stock_gap,
    spline_stay_down: transfers.spline_stay_down if std::ops::Not::not,
    row_turn_extension: transfers.row_turn_extension if Option::is_none,
    lift_profile: transfers.lift_profile,
    exterior_row_links: transfers.exterior_row_links if std::ops::Not::not,
    direct_link_max_length: transfers.direct_link_max_length,
    drop_beside_stock_rim: transfers.drop_beside_stock_rim if is_zero,
    drop_approach_angle: transfers.drop_approach_angle if Option::is_none,
    lift_back_angle: transfers.lift_back_angle if Option::is_none,
    cutting_step_max_length: transfers.cutting_step_max_length if is_zero,
    full_retract_between_pieces: transfers.full_retract_between_pieces if std::ops::Not::not,
    disable_fixture_ramps: entry.disable_fixture_ramps if std::ops::Not::not,
    allow_partial_coverage: schedule.allow_partial_coverage if std::ops::Not::not,
    skip_unlinkable: schedule.skip_unlinkable if std::ops::Not::not,
    clearance: clearance.surface,
    minimum_transfer_plane_point: clearance.minimum_transfer_plane_point if Option::is_none,
    retract_floor_point: clearance.retract_floor_point if Option::is_none,
    cycle_transfer_floor_point: clearance.cycle_transfer_floor_point if Option::is_none,
    safe_distance: clearance.safe_distance,
    retract_distance: clearance.retract_distance,
    reposition_axis_change: clearance.reposition_axis_change,
    stock_margin: stock.margin,
    allow_rapids_inside_stock_bound: stock.allow_rapids_inside_stock_bound,
    rapid_air_links: transfers.rapid_air_links if std::ops::Not::not,
    air_feed_mm_min: transfers.air_feed_mm_min if Option::is_none,
    exact_link_corners: transfers.exact_link_corners if std::ops::Not::not,
    chip_clearance: transfers.chip_clearance if std::ops::Not::not,
    join_contact_transitions: transfers.join_contact_transitions if std::ops::Not::not,
    preferred_start: schedule.preferred_start if Option::is_none,
    preferred_end: schedule.preferred_end if Option::is_none,
    at_run_ends: leads.at_run_ends if std::ops::Not::not,
}
