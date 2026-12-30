use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
};

use chipwise_contact::{
    ClearanceChecker, DistanceSource, LinearMove, PolylineMove, PoseCurve, SweepOptions,
    SweepStatus, ToolPose,
};
use chipwise_cutter::{BoundingCylinder, CutterShape, SegmentRole};
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3, tolerance::ToleranceStage};
use chipwise_stockview::{
    LocalStockClearance, Region, StockBlank, StockScenes, StockView, SweptSource,
    swept_stock_status,
};
use chipwise_toolpath::{CompensationSide, CubicSpline, Feed, MoveKind, PoseSample, Span};
use rayon::prelude::*;

use crate::pipeline::{
    EntryBlock, FixedAxisCurve, LinkRefusal, OpInput, PathCollision, PlanEnv, PlanError,
    PlanErrorKind, PlanWork, PoseHit, PoseObstacles, ResolvedPass, Stage, resolved_curve, stats,
    sweeps::{Piece, piece_count, scene_sweeps},
    validation_options,
};
use crate::select::obstacles::{AvoidHit, AvoidScenes};

use super::{
    ClearedPlane, LeadObstacle, LinkOptions,
    clearance::Turn,
    live::LiveStock,
    stock::{LocalStock, corners, stock_height},
};

pub(super) const ANGULAR_EPS: f64 = 1.0e-12;
pub(super) const CURVE_EPS: f64 = 1.0e-8;
/// Largest angle between the poses a turn about the rotary is asked of the
/// machine at, in radians (2.5 degrees, as lowering turns in steps).
const TURN_STEP: f64 = 2.5 * std::f64::consts::PI / 180.0;

const MAX_AXIAL_BAND_SPLITS: u8 = 4;
const AXIAL_CLEARANCE_RESOLUTION_MM: f64 = 0.05;
/// Finest spacing of the occupancy probe for two-stage axial moves.
const AXIAL_PROBE_STEP_MM: f64 = 0.5;
/// Most probe levels along one axial move.
const AXIAL_PROBE_STEPS: f64 = 64.0;
/// Fed distance kept above the probed stock, beyond the rapid margin.
const AXIAL_PROBE_GAP_MM: f64 = 0.5;
/// Depth an entry may sit in the part beyond what the first pose of its
/// cut does, in mm. It is also the finest the entry's gouge sweep resolves.
const ENTRY_GOUGE_MM: f64 = 0.02;

/// Times the split of an axial move is halved towards the lowest height its
/// rapid part is proved from, after the height read under the tool failed.
const AXIAL_PROOF_HALVINGS: usize = 4;

#[derive(Clone, Copy)]
pub(super) struct Motion {
    pub(super) axis: Unit3,
    pub(super) curve: Curve3,
    pub(super) kind: MoveKind,
}

impl Motion {
    /// A fed descent beside a wall can use the ramp feed down to the
    /// finishing skin. Report the geometry of that move independently of
    /// its feed. A helical ramp can also end directly below its start.
    pub(super) fn movement_kind(self) -> MoveKind {
        if self.kind == MoveKind::Ramp
            && let Curve3::Line { from, to } = self.curve
        {
            let delta = to - from;
            let axis = self.axis.get();
            if delta.dot(axis) < 0.0 && delta.cross(axis).length() <= ANGULAR_EPS * delta.length() {
                return MoveKind::Plunge;
            }
        }
        self.kind
    }

    pub(super) fn line(from: Point3, to: Point3, axis: Unit3, kind: MoveKind) -> Option<Self> {
        (from != to && from.is_finite() && to.is_finite()).then_some(Self {
            axis,
            curve: Curve3::Line { from, to },
            kind,
        })
    }

    pub(super) fn start(self) -> ToolPose {
        ToolPose {
            tip: self.curve.start(),
            axis: self.axis,
        }
    }

    pub(super) fn end(self) -> ToolPose {
        ToolPose {
            tip: self.curve.end(),
            axis: self.axis,
        }
    }
    pub(super) fn path(self) -> FixedAxisCurve {
        FixedAxisCurve::new(self.curve, self.axis)
    }
}

/// The part of `curve` between the fractions `a` and `b` of its length, the
/// parameter of its [FixedAxisCurve], or `None` where a part would be too
/// short to be a curve.
pub(super) fn sub_curve(curve: Curve3, a: f64, b: f64) -> Option<Curve3> {
    let length = curve.length();
    let head = if b < 1.0 {
        super::entry::split(curve, b * length)?.0
    } else {
        curve
    };
    if a > 0.0 {
        super::entry::split(head, a * length).map(|(_, tail)| tail)
    } else {
        Some(head)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SplinePoseCurve {
    curve: CubicSpline,
    axis: Unit3,
    max_speed: f64,
    roundoff: f64,
}

impl SplinePoseCurve {
    pub(crate) fn new(curve: CubicSpline, axis: Unit3) -> Self {
        let control = curve.control_points();
        // The derivative is itself a Bézier curve. Its control polygon
        // bounds speed everywhere, and every material point translates by
        // the same amount at a fixed orientation.
        let max_speed = 3.0
            * control
                .windows(2)
                .map(|p| p[0].distance(p[1]))
                .fold(0.0, f64::max);
        let coordinates = control
            .into_iter()
            .map(|p| p.abs().max_element())
            .fold(0.0, f64::max);
        let roundoff = 64.0 * f64::EPSILON * (coordinates + max_speed);
        Self {
            curve,
            axis,
            max_speed,
            roundoff,
        }
    }

    fn bounds(&self) -> Aabb3 {
        self.curve.bounds().expanded(self.roundoff)
    }
}

impl PoseCurve for SplinePoseCurve {
    fn pose(&self, s: f64) -> ToolPose {
        ToolPose {
            tip: self.curve.point(s),
            axis: self.axis,
        }
    }

    fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
        self.max_speed * (s1 - s0).abs() + self.roundoff
    }

    fn fixed_axis_bounds(&self) -> Option<(Aabb3, Unit3)> {
        Some((self.bounds(), self.axis))
    }

    fn owned(&self) -> Option<(Box<dyn PoseCurve>, usize)> {
        Some((Box::new(*self), size_of::<Self>()))
    }
}

pub(super) fn at(sample: &PoseSample) -> ToolPose {
    ToolPose {
        tip: sample.tip,
        axis: sample.axis,
    }
}

pub(super) fn raised(mut pose: ToolPose, height: f64) -> ToolPose {
    pose.tip += pose.axis.get() * height;
    pose
}

/// The extreme point of a support list along each tool axis. A height is
/// measured from that point to the tip, as [StockBlank::support_from]
/// measures a blank, so the same point gives the same height either way.
#[derive(Default)]
pub(super) struct SupportCache(Mutex<BTreeMap<[u64; 3], Point3>>);

impl SupportCache {
    fn height(&self, points: &[Point3], pose: ToolPose) -> f64 {
        let Some(&first) = points.first() else {
            return f64::NEG_INFINITY;
        };
        let direction = pose.axis.get();
        let key = direction.to_array().map(f64::to_bits);
        let mut extremes = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let extreme = *extremes.entry(key).or_insert_with(|| {
            points.iter().copied().fold(first, |extreme, point| {
                if (point - extreme).dot(direction) > 0.0 {
                    point
                } else {
                    extreme
                }
            })
        });
        (extreme - pose.tip).dot(direction)
    }
}

pub(super) type LineKey = ([u64; 3], [u64; 3], [u64; 3]);

pub(super) fn directed_line_key(from: Point3, to: Point3, axis: Unit3) -> LineKey {
    let key = |point: Point3| point.to_array().map(f64::to_bits);
    (key(from), key(to), key(axis.get()))
}

fn line_key(from: Point3, to: Point3, axis: Unit3) -> LineKey {
    let key = |point: Point3| {
        point.to_array().map(|coordinate| {
            if coordinate == 0.0 {
                0
            } else {
                coordinate.to_bits()
            }
        })
    };
    let mut ends = [key(from), key(to)];
    ends.sort_unstable();
    (ends[0], ends[1], key(axis.get()))
}

// Geometry on env.scene is fixed for this operation. This cache contains
// only exact, certified chords. It survives stock commits because stock is
// checked independently. The machine's own verdicts, clear or not, are kept
// apart: a machine can reach a line on more than one rotary branch, so its
// verdict is kept for the line in one direction from one seed pose.
#[derive(Default)]
pub(super) struct LineCertificates {
    clear: Mutex<BTreeSet<LineKey>>,
    machine: Mutex<HashMap<MachineKey, Option<PoseHit>>>,
}

/// A directed line at one axis and the pose its branch is seeded from.
type MachineKey = (LineKey, [u64; 3], [u64; 3]);

fn machine_key(seed: ToolPose, from: Point3, to: Point3, axis: Unit3) -> MachineKey {
    let bits = |v: Vec3| v.to_array().map(f64::to_bits);
    (
        directed_line_key(from, to, axis),
        bits(seed.tip),
        bits(seed.axis.get()),
    )
}

impl LineCertificates {
    fn key(motion: Motion) -> Option<LineKey> {
        let Curve3::Line { from, to } = motion.curve else {
            return None;
        };
        Some(line_key(from, to, motion.axis))
    }

    fn contains(&self, key: LineKey) -> bool {
        self.clear
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&key)
    }

    fn insert(&self, key: LineKey) {
        self.clear
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key);
    }

    /// The machine's verdict on a straight chord at one axis from one seed,
    /// asked once.
    fn machine(&self, key: MachineKey, ask: impl FnOnce() -> Option<PoseHit>) -> Option<PoseHit> {
        let cache = || self.machine.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(verdict) = cache().get(&key) {
            return verdict.clone();
        }
        let verdict = ask();
        cache().insert(key, verdict.clone());
        verdict
    }
}

/// Most chords a curved link motion is split into for the machine.
const MAX_MACHINE_CHORDS: f64 = 1024.0;

/// How far in mm below the machine's safe height a retract to it stops,
/// so the top of the link is not judged right at the end of travel.
const MACHINE_SAFE_MARGIN: f64 = 1.0;

/// What the machine met on the link motions tried for one piece.
#[derive(Default)]
pub(super) struct LinkMachine {
    hit: Mutex<Option<PoseHit>>,
    /// Where the links now being tried leave from: the end of the previous
    /// piece, reached on the branch lowering continues on. `None` judges
    /// each motion from its own start.
    seed: Mutex<Option<ToolPose>>,
    /// Set while a refusal asks whether the same links pass without the
    /// machine. No verdict is asked for or recorded then.
    ignored: AtomicBool,
}

impl LinkMachine {
    /// Judge the link motions tried from now on from `seed`.
    pub(super) fn seed(&self, seed: Option<ToolPose>) {
        *self.seed.lock().unwrap_or_else(|e| e.into_inner()) = seed;
    }

    fn seed_or(&self, start: ToolPose) -> ToolPose {
        self.seed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or(start)
    }

    fn record(&self, hit: &PoseHit) {
        let key = |hit: &PoseHit| {
            (
                hit.first.clone(),
                hit.second.clone(),
                hit.location.to_array().map(f64::to_bits),
            )
        };
        let mut kept = self.hit.lock().unwrap_or_else(|e| e.into_inner());
        // Candidates can be checked in parallel. Keep a stable witness.
        if kept
            .as_ref()
            .is_none_or(|previous| key(hit) < key(previous))
        {
            *kept = Some(hit.clone());
        }
    }
}

type StockKey = (LineKey, u64, bool);
const MAX_STOCK_CERTIFICATES: usize = 8192;

/// Results for this one stock snapshot. Sweep subdivision can depend on
/// direction, so keep the endpoints in execution order.
#[derive(Default)]
pub(super) struct StockCertificates {
    entries: Mutex<HashMap<StockKey, bool>>,
    hits: AtomicUsize,
}

impl StockCertificates {
    pub(super) fn hits(&self) -> usize {
        self.hits.load(Ordering::Relaxed)
    }

    fn query(
        &self,
        from: ToolPose,
        to: ToolPose,
        cutting: bool,
        margin: f64,
        sweep: impl FnOnce() -> Result<bool, PlanError>,
    ) -> Result<bool, PlanError> {
        let key = (
            directed_line_key(from.tip, to.tip, from.axis),
            margin.to_bits(),
            cutting,
        );
        let cache = || self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&clear) = cache().get(&key) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Ok(clear);
        }
        let clear = sweep()?;
        let mut entries = cache();
        if entries.len() == MAX_STOCK_CERTIFICATES {
            entries.clear();
        }
        entries.insert(key, clear);
        Ok(clear)
    }
}

/// Most straight cuts kept in a [CutTrack]. Older ones are forgotten.
const CUT_TRACK_CHORDS: usize = 4096;
/// Distance in mm a pose may stand to the side of an earlier cut and still
/// count as over it.
const CUT_TRACK_SIDE_MM: f64 = 0.005;

/// The straight and circular cuts an operation has made so far, in order.
///
/// A pose on one of them, or straight above it along the tool axis, is in
/// space the tool has already been in, provided the tool gets no narrower
/// upward: every cross-section of the raised tool then lies inside the
/// cross-section the tool had at that height when it made the cut. No
/// stock is left there whatever a stock model from before the operation
/// says, and however close the walls of the tool's own slot stand.
#[derive(Default)]
pub(super) struct CutTrack(Mutex<Vec<(u64, Curve3, Unit3)>>);

impl CutTrack {
    fn cuts(&self) -> std::sync::MutexGuard<'_, Vec<(u64, Curve3, Unit3)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Add a cut made at one tool axis: a line, or an arc in a plane square
    /// to the axis. Other cuts are not kept.
    pub(super) fn record(&self, curve: Curve3, axis: Unit3) {
        match curve {
            Curve3::Line { .. } => {}
            Curve3::Arc { normal, .. } if normal.get().dot(axis.get()).abs() >= 1.0 - 1e-12 => {}
            _ => return,
        }
        let mut cuts = self.cuts();
        let serial = cuts.last().map_or(0, |last| last.0 + 1);
        if cuts.len() == 2 * CUT_TRACK_CHORDS {
            cuts.drain(..CUT_TRACK_CHORDS);
        }
        cuts.push((serial, curve, axis));
    }

    /// A mark to [Self::rewind] to.
    pub(super) fn mark(&self) -> u64 {
        self.cuts().last().map_or(0, |last| last.0 + 1)
    }

    /// Forget the cuts recorded since a mark.
    pub(super) fn rewind(&self, mark: u64) {
        self.cuts().retain(|cut| cut.0 < mark);
    }

    /// Whether a pose is on an earlier cut or straight above it.
    fn covers(&self, pose: ToolPose) -> bool {
        let axis = pose.axis.get();
        // Whether the pose stands over a point of the cut.
        let over = |point: Point3| {
            let above = pose.tip - point;
            let height = above.dot(axis);
            height >= -CUT_TRACK_SIDE_MM && (above - axis * height).length() <= CUT_TRACK_SIDE_MM
        };
        self.cuts().iter().rev().any(|&(_, curve, along)| {
            if along.get().dot(axis) < 1.0 - 1e-12 {
                return false;
            }
            match curve {
                Curve3::Line { from, to } => {
                    let chord = to - from;
                    let length_squared = chord.length_squared();
                    let s = if length_squared > 0.0 {
                        ((pose.tip - from).dot(chord) / length_squared).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    over(from + chord * s)
                }
                Curve3::Arc {
                    from,
                    to,
                    center,
                    normal,
                } => {
                    let normal = normal.get();
                    let flat = |point: Point3| {
                        let out = point - center;
                        out - normal * out.dot(normal)
                    };
                    let (start, end, out) = (flat(from), flat(to), flat(pose.tip));
                    let radius = start.length();
                    if out.length() <= CUT_TRACK_SIDE_MM || radius <= CUT_TRACK_SIDE_MM {
                        return false;
                    }
                    // The pose's direction from the centre lies within the
                    // sweep from `start` round to `end` about the normal.
                    let turn = |a: Vec3, b: Vec3| a.cross(b).dot(normal);
                    let within = if from == to {
                        true
                    } else if turn(start, end) >= 0.0 && start.dot(end) > -radius * radius {
                        turn(start, out) >= 0.0 && turn(out, end) >= 0.0
                    } else {
                        // A sweep of a half turn or more: outside the
                        // short way back from `end` to `start`.
                        !(turn(end, out) > 0.0 && turn(out, start) > 0.0)
                    };
                    within && over(center + out * (radius / out.length()))
                }
                Curve3::Helix { .. } => false,
            }
        })
    }
}

pub(super) struct LinkAvoids<'a> {
    scenes: &'a AvoidScenes<'a>,
    block: Mutex<Option<AvoidHit<'a>>>,
}

impl<'a> LinkAvoids<'a> {
    pub(super) fn new(scenes: &'a AvoidScenes<'a>) -> Self {
        Self {
            scenes,
            block: Mutex::default(),
        }
    }

    fn record(&self, hit: AvoidHit<'a>) {
        let order = |a: AvoidHit<'_>, b: AvoidHit<'_>| {
            a.trim_pass
                .cmp(&b.trim_pass)
                .then_with(|| a.name.cmp(b.name))
                .then_with(|| a.at.x.total_cmp(&b.at.x))
                .then_with(|| a.at.y.total_cmp(&b.at.y))
                .then_with(|| a.at.z.total_cmp(&b.at.z))
        };
        let mut blocked = self.block.lock().unwrap_or_else(|e| e.into_inner());
        // Candidate spans can be queried in parallel. Keep a stable witness,
        // even when more than one rejected candidate enters an avoid zone.
        if blocked.is_none_or(|previous| order(hit, previous).is_lt()) {
            *blocked = Some(hit);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct EntryScreen<'a> {
    pub(super) stock: &'a dyn StockView,
    pub(super) sweep_cutting_entries: bool,
}

pub(super) struct LinkDiagnostics<'a> {
    seed: Option<ToolPose>,
    hit: Option<PoseHit>,
    avoid_hit: Option<AvoidHit<'a>>,
    entry_held: bool,
    boundary_held: bool,
}

pub(super) struct Checks<'a, 'job, 'env> {
    pub(super) job: &'a OpInput<'job>,
    pub(super) env: &'a PlanEnv<'env>,
    pub(super) options: &'a LinkOptions,
    pub(super) scene_checked: bool,
    pub(super) prepared_contacts: super::PreparedContacts<'a>,
    pub(super) fixture_relink: bool,
    pub(super) bands: &'a [BoundingCylinder],
    /// Continuous evidence for requested transfer clearances on the batch
    /// predecessor. Final chronology is checked separately on the full path.
    pub(super) proof: Option<chipwise_stockview::motion::StockMotion>,
    pub(super) stock_support: &'a [Point3],
    pub(super) support_cache: &'a SupportCache,
    pub(super) line_certificates: &'a LineCertificates,
    pub(super) material: super::limits::Scope<'a>,
    pub(super) stock_certificates: &'a StockCertificates,
    /// The cuts this operation has made so far.
    pub(super) cut_track: &'a CutTrack,
    pub(super) virtual_stock: bool,
    #[cfg(test)]
    pub(super) test_fault: super::TestFault,
    pub(super) fixed: &'a ClearanceChecker<'a>,
    pub(super) avoid: Option<LinkAvoids<'a>>,
    /// Machine bodies and travel met by link motions.
    pub(super) machine: LinkMachine,
    pub(super) stock_bounds: Option<Aabb3>,
    /// The incoming stock's proven enclosure, where its model has one.
    /// With `stock_bounds` it bounds the stock rapids keep out of.
    pub(super) stock_blank: Option<StockBlank>,
    pub(super) stock: Option<&'a StockScenes<'a>>,
    pub(super) local_stock: Option<LocalStock<'a>>,
    pub(super) entry_screen: Option<EntryScreen<'a>>,
    pub(super) incoming_stock: Option<&'a dyn StockView>,
    /// Height fields of the stock these checks run against.
    pub(super) live: Option<&'a LiveStock<'a>>,
    pub(super) finish_stock: Option<&'a super::finish_stock::Check<'a, 'job, 'env>>,
    pub(super) count: &'a AtomicUsize,
    pub(super) radius: f64,
    /// See [super::stock::travel_clearance].
    pub(super) travel_clearance: f64,
    /// Depth in mm an entry may sit in the part while one is being checked,
    /// as the bits of an `f64`. Not a number outside an entry check.
    pub(super) entry_gouge: AtomicU64,
    /// Set when the part stopped a move only because an entry is held to
    /// less than the cut's tolerance.
    pub(super) entry_held: std::sync::atomic::AtomicBool,
    /// A proposed connector lacked both permission and a proof of air.
    /// Diagnostic only, reset before each piece's entry search.
    pub(super) boundary_held: std::sync::atomic::AtomicBool,
}

fn cutter_offsets(axis: Vec3, radius: f64) -> impl Iterator<Item = Vec3> {
    let side = Unit3::new(axis.any_orthonormal_vector()).map_or(Vec3::X, Unit3::get);
    let other = axis.cross(side);
    // Eight rim directions at 45 degree steps, without trigonometry.
    let half = std::f64::consts::FRAC_1_SQRT_2;
    std::iter::once(Vec3::ZERO).chain(
        [
            (1.0, 0.0),
            (half, half),
            (0.0, 1.0),
            (-half, half),
            (-1.0, 0.0),
            (-half, -half),
            (0.0, -1.0),
            (half, -half),
        ]
        .map(|(cos, sin)| (side * cos + other * sin) * radius),
    )
}

impl<'a> Checks<'a, '_, '_> {
    pub(super) fn error(&self, at: Point3, kind: PlanErrorKind, message: &str) -> PlanError {
        PlanError::new(&self.job.op, Stage::Linking, Some(at), kind, message)
    }

    pub(super) fn no_entry(&self, pose: ToolPose) -> PlanError {
        self.blocked_entry(pose, None)
    }

    /// The refusal for a piece no entry reaches, saying what blocks it when
    /// that is known. A blocked withdrawal is placed at `pose`, the end of
    /// the previous piece; any other refusal at the piece's start.
    pub(super) fn blocked_entry(&self, pose: ToolPose, block: Option<EntryBlock>) -> PlanError {
        const NO_ENTRY: &str = "No admissible entry, lead-in or link reaches this piece.";
        let why = block.map_or_else(|| if self.material.active() {
            "Check the selected machining limits and the stock along the entry. A cutting approach must remain inside those limits wherever it can meet stock."
        } else {
            "Could not verify a clear approach. Check the entry position, tool orientation and remaining stock."
        }, EntryBlock::explanation);
        let mut error = self.error(
            pose.tip,
            PlanErrorKind::NoAdmissibleEntry,
            &format!("{NO_ENTRY} {why}"),
        );
        let stock_above_tip_mm = if matches!(block, Some(EntryBlock::Withdrawal { .. })) {
            None
        } else {
            self.incoming_stock
                .and_then(|stock| stock_height(stock, pose.tip, pose.axis))
                .filter(|&height| height.is_finite() && height >= 0.05)
        };
        error.link_refusal = Some(LinkRefusal::Entry {
            block,
            stock_above_tip_mm,
        });
        error.entry_attempt = Some(Box::new(crate::pipeline::EntryAttempt {
            pose,
            descent: None,
            obstacle: block.map(|_| LeadObstacle::Stock),
            gouge_at: None,
            assembly: self.env.assembly.clone(),
        }));
        if let Some(height) = stock_above_tip_mm {
            error.message.push_str(&format!(
                " Incoming stock stands {height:.1} mm above the tool tip at this entry point."
            ));
        }
        error
    }

    /// Whether the shank or holder, not the flutes, meets stock with the
    /// tool standing at `pose`. Then no entry can reach a cut that starts
    /// there. A stock that cannot be read is not taken to meet it.
    pub(super) fn holder_meets_stock(&self, pose: ToolPose) -> Result<bool, PlanError> {
        if self.stock_bounds.is_none()
            || self.bands_disjoint(Aabb3::from_points([pose.tip]), pose.axis, 0.0, true)
            || self.entry_screen.is_none()
                && self.scoped_stock().is_none()
                && self.local_sweep_stock().is_none()
                && self.stock.is_none()
                && self.fallback_stock(pose.tip)?.is_none()
        {
            return Ok(false);
        }
        let path = FixedAxisCurve::new(
            Curve3::Line {
                from: pose.tip,
                to: pose.tip,
            },
            pose.axis,
        );
        Ok(!self.stock_sweep(&path, true, 0.0)?)
    }

    /// Whether stock stands above the flutes, within the stock margin of
    /// the cutter, over a tool that ends a cut at `pose`: lifting it out
    /// straight would rub the shank on that stock.
    pub(super) fn stock_above_flutes(&self, pose: ToolPose) -> bool {
        let margin = self.options.stock.margin;
        let top = self.stock_top(pose);
        self.local_stock.is_some()
            && top + margin >= self.env.assembly.cutter().flute_length()
            && !self.withdrawal_above_flutes_is_clear(pose, top, margin)
    }

    pub(super) fn contact(&self, at: Point3, error: chipwise_contact::ContactError) -> PlanError {
        super::contact_error(self.job, Some(at), error)
    }

    fn sweep(&self) -> SweepOptions {
        SweepOptions {
            tolerance: self.env.tolerance.share(ToleranceStage::Contact),
            ..SweepOptions::default()
        }
    }

    pub(super) fn scene_clear(&self, path: &dyn PoseCurve) -> Result<bool, PlanError> {
        if self.entry_screen.is_some() {
            return Ok(self.sampled_scene_clear(path, 0));
        }
        Ok(self.scene_blocked_at(path)?.is_none())
    }

    fn scene_blocked_at(&self, path: &dyn PoseCurve) -> Result<Option<Point3>, PlanError> {
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        if let Some(avoid) = &self.avoid
            && let Some(at) = self.avoid_blocked_at(avoid, path)?
        {
            return Ok(Some(at));
        }
        self.fixed_scene_blocked_at(path)
    }

    fn fixed_scene_blocked_at(&self, path: &dyn PoseCurve) -> Result<Option<Point3>, PlanError> {
        self.fixed_scene_blocked_with_margin(path, 0.0)
    }

    /// Check `entry` moves with the cutter held out of the part. A cut may
    /// sit in the part by the operation's whole tolerance, which for a
    /// coarse finish is a tenth of a millimetre. An entry has no reason to
    /// touch the part: it ends on the first pose of its cut, so it may sit
    /// as deep as that pose does and no deeper than the sweep can resolve.
    pub(super) fn entering<T>(&self, cut_start: ToolPose, entry: impl FnOnce() -> T) -> T {
        self.joining(&[cut_start], entry)
    }

    /// As [Self::entering] for moves that join several cut poses: they may
    /// sit as deep in the part as the deepest of those poses.
    pub(super) fn joining<T>(&self, cuts: &[ToolPose], moves: impl FnOnce() -> T) -> T {
        let total = self.env.tolerance.total();
        let depth = cuts
            .iter()
            .map(|cut| {
                self.fixed
                    .pose_report(cut.tip, cut.axis)
                    .map_or(f64::NAN, |report| report.gouge.depth.max(0.0))
            })
            .fold(0.0, f64::max);
        let depth = (depth + ENTRY_GOUGE_MM).min(total);
        let outer = self.entry_gouge.swap(depth.to_bits(), Ordering::Relaxed);
        let result = moves();
        self.entry_gouge.store(outer, Ordering::Relaxed);
        result
    }

    /// Whether entry `moves` onto `cut_start` are clear: `Some(true)` with
    /// the cutter held out of the part as [Self::entering] holds it,
    /// `Some(false)` only when given the cut's own tolerance in the part,
    /// and `None` when blocked either way. An entry of the second kind is
    /// for a cut that has no entry of the first: one run on off the end of
    /// a ruled flank can sit deeper in a twisted blade than the cut does.
    pub(super) fn entry_fit(
        &self,
        cut_start: ToolPose,
        moves: &[Motion],
    ) -> Result<Option<bool>, PlanError> {
        self.entry_held.store(false, Ordering::Relaxed);
        if self.entering(cut_start, || self.path(moves, self.material.incoming()))? {
            return Ok(Some(true));
        }
        let held = self.entry_held.swap(false, Ordering::Relaxed);
        Ok((held && self.path(moves, self.material.incoming())?).then_some(false))
    }

    /// Depth a move may sit in the part: the cut tolerance, or less while
    /// an entry is being checked.
    fn gouge_credit(&self) -> f64 {
        let total = self.env.tolerance.total();
        let entry = f64::from_bits(self.entry_gouge.load(Ordering::Relaxed));
        if entry.is_nan() { total } else { entry }
    }

    fn fixed_scene_blocked_with_margin(
        &self,
        path: &dyn PoseCurve,
        margin: f64,
    ) -> Result<Option<Point3>, PlanError> {
        // The gouge sweep allows a penetration of its tolerance and resolves
        // no finer than that, so the credit is also its resolution.
        let credit = self.gouge_credit();
        if margin == 0.0 && self.fixed.sweep_bounds_clear(path, credit) {
            stats::record(|work| work.bounded_path_checks += 1);
            return Ok(None);
        }
        let map = |err| self.contact(path.pose(0.0).tip, err);
        let clearance = SweepOptions {
            required_margin: margin,
            ..self.sweep()
        };
        let gouge = SweepOptions {
            tolerance: credit,
            // Gouge verification credits the allowed cut penetration. A
            // non-cutting rapid must keep its full gap after that debit.
            required_margin: if margin > 0.0 { margin + credit } else { 0.0 },
            ..clearance
        };
        // Most link motions clear. A long one is swept in pieces in
        // parallel, and is clear when every piece is; anything else is
        // swept whole below, so a refusal and its location are unchanged.
        let count = piece_count(path);
        if count > 1 {
            let pieces: Vec<_> = Piece::split(path, count).collect();
            let clear = pieces
                .par_iter()
                .map(|piece| {
                    let swept = self.fixed.swept_clearance(piece, clearance).ok()?;
                    if blocked_at(piece, swept.status).is_some() {
                        return None;
                    }
                    let cut = self.fixed.swept_gouge(piece, gouge).ok()?;
                    blocked_at(piece, cut.status)
                        .is_none()
                        .then_some(swept.evaluations + cut.evaluations)
                })
                .collect::<Option<Vec<_>>>();
            if let Some(evaluations) = clear {
                self.count.fetch_add(2 * count, Ordering::Relaxed);
                stats::sweep_evaluations(evaluations.into_iter().sum());
                return Ok(None);
            }
        }
        self.count.fetch_add(1, Ordering::Relaxed);
        let report = self.fixed.swept_clearance(path, clearance).map_err(map)?;
        stats::sweep_evaluations(report.evaluations);
        if let Some(at) = blocked_at(path, report.status) {
            return Ok(Some(at));
        }
        // Near a cutting endpoint gouge may need a finer subdivision than
        // assembly collision. Keep the sweeps independent to avoid repeating
        // the tilted assembly query at all of the gouge subdivision points.
        self.count.fetch_add(1, Ordering::Relaxed);
        let report = self.fixed.swept_gouge(path, gouge).map_err(map)?;
        stats::sweep_evaluations(report.evaluations);
        let blocked = blocked_at(path, report.status);
        if blocked.is_some() && credit < self.env.tolerance.total() {
            self.entry_held.store(true, Ordering::Relaxed);
        }
        Ok(blocked)
    }

    fn avoid_blocked_at(
        &self,
        avoid: &LinkAvoids<'a>,
        path: &dyn PoseCurve,
    ) -> Result<Option<Point3>, PlanError> {
        let hit = avoid
            .scenes
            .sweep_hit(self.env.assembly, path, self.sweep())
            .map_err(|error| self.contact(path.pose(0.0).tip, error))?;
        Ok(hit.map(|hit| {
            avoid.record(hit);
            hit.at
        }))
    }

    /// Forget the avoid zones and machine bodies met so far.
    pub(super) fn reset_avoid(&self) {
        if let Some(avoid) = &self.avoid {
            *avoid.block.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        *self.machine.hit.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Save the scratch witnesses and machine seed of the surrounding
    /// link. Clearance certificates and stock dependencies are retained.
    pub(super) fn link_diagnostics(&self) -> LinkDiagnostics<'a> {
        LinkDiagnostics {
            seed: *self.machine.seed.lock().unwrap_or_else(|e| e.into_inner()),
            hit: self
                .machine
                .hit
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            avoid_hit: self.avoid_hit(),
            entry_held: self.entry_held.load(Ordering::Relaxed),
            boundary_held: self.boundary_held.load(Ordering::Relaxed),
        }
    }

    pub(super) fn restore_link_diagnostics(&self, before: LinkDiagnostics<'a>) {
        self.machine.seed(before.seed);
        *self.machine.hit.lock().unwrap_or_else(|e| e.into_inner()) = before.hit;
        if let Some(avoid) = &self.avoid {
            *avoid.block.lock().unwrap_or_else(|e| e.into_inner()) = before.avoid_hit;
        }
        self.entry_held.store(before.entry_held, Ordering::Relaxed);
        self.boundary_held
            .store(before.boundary_held, Ordering::Relaxed);
    }

    /// The machine provider while link motions are checked against it. The
    /// entry screen leaves it out: the screen only refuses what fails with
    /// its checks relaxed, and the machine has its own refusal.
    fn machine_provider(&self) -> Option<&dyn PoseObstacles> {
        self.env.pose_obstacles.filter(|_| {
            self.entry_screen.is_none() && !self.machine.ignored.load(Ordering::Relaxed)
        })
    }

    /// How far above `surface` a full retract can climb so that every one of
    /// `poses`, withdrawn or approached along its own axis, stays below the
    /// machine's safe height by `MACHINE_SAFE_MARGIN`. Asked only once the
    /// machine has met a link motion tried for this piece, and `None` while
    /// the machine is not being asked, or when it does not know a safe
    /// height for every pose.
    pub(super) fn machine_safe_raise(
        &self,
        surface: chipwise_toolpath::Clearance,
        poses: impl IntoIterator<Item = ToolPose>,
    ) -> Option<f64> {
        if self
            .machine
            .hit
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
        {
            return None;
        }
        let obstacles = self.machine_provider()?;
        let mut raise = f64::INFINITY;
        for pose in poses {
            let height = obstacles.safe_height(pose.tip, pose.axis)? - MACHINE_SAFE_MARGIN;
            let top = pose.tip + pose.axis.get() * height;
            raise = raise.min(super::clearance::height_above(surface, top));
        }
        raise.is_finite().then_some(raise)
    }

    fn machine_found(&self, hit: Option<PoseHit>) -> Option<PoseHit> {
        // A finding that could not be resolved blocks the move as well.
        if let Some(hit) = &hit {
            self.machine.record(hit);
        }
        hit
    }

    /// The machine's finding on a link motion at one tool axis, on the
    /// branch continued from the link's seed. A straight line is asked once
    /// per direction and seed and the verdict kept with the line
    /// certificates. An arc or helix is asked chord by chord, each no longer
    /// than the tool radius, from its start pose to its end pose.
    pub(super) fn machine_blocked(&self, motion: Motion) -> Option<PoseHit> {
        let obstacles = self.machine_provider()?;
        let seed = self.machine.seed_or(motion.start());
        let hit = match motion.curve {
            Curve3::Line { from, to } => {
                self.line_certificates
                    .machine(machine_key(seed, from, to, motion.axis), || {
                        stats::record(|work| work.machine_chord_checks += 1);
                        obstacles.path_hit_from(seed, &[motion.start(), motion.end()])
                    })
            }
            curve => {
                let length = curve.length();
                self.machine_chords(obstacles, seed, length, |s| ToolPose {
                    tip: curve.point_at(length * s),
                    axis: motion.axis,
                })
            }
        };
        self.machine_found(hit)
    }

    /// The machine's finding on a move whose tip follows a straight line
    /// while the axis turns, as the provider interpolates it.
    fn machine_pose_change(&self, from: ToolPose, to: ToolPose) -> Option<PoseHit> {
        let obstacles = self.machine_provider()?;
        stats::record(|work| work.machine_chord_checks += 1);
        let seed = self.machine.seed_or(from);
        self.machine_found(obstacles.path_hit_from(seed, &[from, to]))
    }

    fn machine_spline(&self, path: &SplinePoseCurve) -> Option<PoseHit> {
        let obstacles = self.machine_provider()?;
        let seed = self.machine.seed_or(path.pose(0.0));
        // The control polygon bounds the spline's length.
        let hit = self.machine_chords(obstacles, seed, path.max_speed, |s| path.pose(s));
        self.machine_found(hit)
    }

    /// Chords along a curve, each seeded from the end of the one before.
    fn machine_chords(
        &self,
        obstacles: &dyn PoseObstacles,
        seed: ToolPose,
        length: f64,
        pose: impl Fn(f64) -> ToolPose,
    ) -> Option<PoseHit> {
        let step = if self.radius > 0.0 { self.radius } else { 1.0 };
        let chords = (length / step).ceil().clamp(1.0, MAX_MACHINE_CHORDS);
        let count = chords as u32;
        let poses: Vec<_> = (0..=count).map(|i| pose(f64::from(i) / chords)).collect();
        stats::record(|work| work.machine_chord_checks += count as usize);
        obstacles.path_hit_from(seed, &poses)
    }

    /// The machine's refusal, naming both bodies, when a machine finding
    /// was met and `retry` passes with the machine ignored: the machine
    /// alone kept every way from working.
    pub(super) fn machine_refusal(
        &self,
        retry: impl FnOnce() -> Result<bool, PlanError>,
    ) -> Result<Option<PlanError>, PlanError> {
        let Some(hit) = self
            .machine
            .hit
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        else {
            return Ok(None);
        };
        self.machine.ignored.store(true, Ordering::Relaxed);
        let passes = retry();
        self.machine.ignored.store(false, Ordering::Relaxed);
        Ok(passes?.then(|| PlanError::machine(&self.job.op, Stage::Linking, hit)))
    }

    /// Keep a scene certificate only while the machine is being asked too.
    fn certify(&self, key: LineKey) {
        if !self.machine.ignored.load(Ordering::Relaxed) {
            self.line_certificates.insert(key);
        }
    }

    pub(super) fn avoid_error(&self, pass: u32) -> Option<PlanError> {
        self.avoid_hit()
            .map(|hit| hit.error(self.job, Stage::Linking, Some(pass)))
    }

    pub(super) fn entry_avoid_error(&self, pass: u32) -> Option<PlanError> {
        // A rejected candidate near an automatically protected flat does not
        // establish why the cutting piece has no entry. Preserve the entry
        // diagnostic and its incoming stock witness in that case.
        self.avoid_hit()
            .filter(|hit| !hit.trim_pass)
            .map(|hit| hit.error(self.job, Stage::Linking, Some(pass)))
    }

    fn avoid_hit(&self) -> Option<AvoidHit<'a>> {
        *self
            .avoid
            .as_ref()?
            .block
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn line_clear(&self, motion: Motion) -> Result<bool, PlanError> {
        if self.entry_screen.is_some() {
            return Ok(self.sampled_scene_clear(&motion.path(), 0));
        }
        if motion.curve.validate(CURVE_EPS).is_err() {
            return Ok(false);
        }
        self.certified_line(motion, true)
    }

    fn certified_line(&self, motion: Motion, exterior: bool) -> Result<bool, PlanError> {
        let Some(key) = LineCertificates::key(motion) else {
            if self.machine_blocked(motion).is_some() {
                return Ok(false);
            }
            return self.scene_clear(&motion.path());
        };
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        // The machine's verdict depends on the seed, so a scene
        // certificate does not answer for it.
        if self.machine_blocked(motion).is_some() {
            return Ok(false);
        }
        if self.line_certificates.contains(key) {
            return Ok(true);
        }
        let path = motion.path();
        let clear = if self
            .fixed
            .sweep_bounds_clear(&path, self.env.tolerance.total())
            || exterior
                && (self
                    .local_stock
                    .as_ref()
                    .is_some_and(LocalStock::allows_boundary_fallback)
                    && self.fixed_bands_disjoint(motion, 0.0)
                    || self.exterior_scene(motion))
        {
            match &self.avoid {
                Some(avoid) => self.avoid_blocked_at(avoid, &path)?.is_none(),
                None => true,
            }
        } else {
            self.scene_clear(&path)?
        };
        if clear {
            self.certify(key);
        }
        Ok(clear)
    }

    fn exterior_scene(&self, motion: Motion) -> bool {
        let from = motion.start();
        let to = motion.end();
        let lower_band = self.bands.iter().map(|band| band.z_low).fold(0.0, f64::min);
        let gap = lower_band - self.stock_top(from).max(self.stock_top(to)) - self.job.allowance;
        let length = from.tip.distance(to.tip);
        // Support only selects inexpensive exterior stations. It need not
        // enclose fixtures. The actual scene verifies every chord interval
        // at the unchanged axis using its full material displacement bound.
        let count = (length / gap).ceil().max(1.0);
        if !gap.is_finite() || gap <= 0.0 || count > 16.0 {
            return false;
        }
        let segments = count as u32;
        let samples: Vec<_> = (0..=segments)
            .map(|i| (from.tip.lerp(to.tip, f64::from(i) / count), motion.axis))
            .collect();
        let roundoff =
            16.0 * f64::EPSILON * (from.tip.abs().max(to.tip.abs()).max_element() + length);
        let bounds = vec![length / count + roundoff; segments as usize];
        self.count.fetch_add(1, Ordering::Relaxed);
        stats::record(|work| work.bounded_path_checks += 1);
        self.fixed.path_clear(&samples, &bounds).is_ok()
    }

    /// The margin travel keeps from stock this operation has not cut: at
    /// least `base`, and at least the stock model's own sampling error
    /// plus the tolerance (#241). Unchanged with exact stock. This reserve
    /// alone cannot cover missed material. The selected route also undergoes
    /// a continuous check on the incoming solid and earlier cuts.
    ///
    /// Only for moves that do not cut and are not over the operation's own
    /// cuts. Cutting moves, leads, entries and the descent onto a cut keep
    /// their margins, as do moves the cut track or a retrace certifies.
    pub(super) fn travel_margin(&self, base: f64) -> f64 {
        base.max(self.travel_clearance)
    }

    pub(super) fn exterior_transfer(&self, motions: &[Motion]) -> Result<bool, PlanError> {
        let margin = self.travel_margin(self.options.stock.margin);
        for &motion in motions {
            if !self.stock_clear(motion, false, margin)? || !self.line_clear(motion)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn rapid_margin(&self) -> f64 {
        self.travel_margin(self.options.stock.margin + self.motion_execution_margin())
    }

    /// Local air transfers must clear the stock support with the rapid
    /// margin. Until a low-motion proof can reserve that margin inside a
    /// previously cleared lane, leave those connections at feed.
    pub(super) fn lateral_air_rapid(&self, motion: Motion) -> Result<bool, PlanError> {
        Ok(self.above_stock(motion, self.rapid_margin(), false) && self.air_rapid(motion)?)
    }

    /// Whether `curve` may meet the incoming stock, which rapids keep out of
    /// unless the options allow them. The stock is taken as its box cut down
    /// to its proven blank, so turning the part does not change the answer.
    /// The whole curve counts, not only its ends; touching is meeting.
    pub(super) fn rapid_meets_stock(&self, curve: &Curve3) -> bool {
        !self.options.stock.allow_rapids_inside_stock_bound
            && self.stock_bounds.is_some_and(|bounds| {
                meets_stock_bound(bounds, self.stock_blank, curve, self.env.tolerance.total())
            })
    }

    /// The greatest `axis · (p - origin)` over the incoming stock rapids
    /// keep out of.
    fn stock_reach(&self, origin: Point3, axis: Unit3) -> Option<f64> {
        let corner = corners(self.stock_bounds?)
            .into_iter()
            .map(|corner| (corner - origin).dot(axis.get()))
            .fold(f64::NEG_INFINITY, f64::max);
        Some(
            self.stock_blank
                .map_or(corner, |blank| corner.min(blank.support_from(origin, axis))),
        )
    }

    /// Keep the original stock-bound policy even after proving stock clearance.
    pub(super) fn air_rapid(&self, motion: Motion) -> Result<bool, PlanError> {
        if self.machine_blocked(motion).is_some() {
            return Ok(false);
        }
        if self.rapid_meets_stock(&motion.curve) {
            return Ok(false);
        }
        // An uncertifiable candidate keeps its fed motion.
        let margin = self.rapid_margin();
        match self.stock_clear(motion, false, margin).and_then(|clear| {
            if !clear {
                return Ok(false);
            }
            let path = motion.path();
            self.env.cancellation.check(&self.job.op, Stage::Linking)?;
            if let Some(avoid) = &self.avoid
                && avoid
                    .scenes
                    .sweep_hit(
                        self.env.assembly,
                        &path,
                        SweepOptions {
                            required_margin: margin,
                            ..self.sweep()
                        },
                    )
                    .map_err(|error| self.contact(motion.start().tip, error))?
                    .is_some()
            {
                return Ok(false);
            }
            Ok(self.fixed_bands_disjoint(motion, margin)
                || self
                    .fixed_scene_blocked_with_margin(&path, margin)?
                    .is_none())
        }) {
            Err(error) if error.kind == PlanErrorKind::CollisionUnresolved => Ok(false),
            result => result,
        }
    }

    /// Avoid a long scene search between rows. A positive enclosure
    /// screen still needs the usual stock, scene and machine checks.
    pub(super) fn try_exterior_row(&self, motion: Motion) -> Result<bool, PlanError> {
        let margin = self.travel_margin(self.options.stock.margin);
        Ok(self.fixed_bands_disjoint(motion, 0.0)
            && self.stock_enclosure_clear(motion, false, margin)
            && self.line_clear(motion)?)
    }

    /// Try the complete route between two R stations against incoming stock.
    /// The fixed-axis lines let the stock prove clearance for each widened
    /// assembly band, even where its bounding box covers material elsewhere.
    pub(super) fn try_cycle_transfer(&self, motions: &[Motion]) -> Result<bool, PlanError> {
        let margin = self.travel_margin(self.options.stock.margin);
        for &motion in motions {
            if !self.stock_enclosure_clear(motion, false, margin) {
                let Some(local) = &self.local_stock else {
                    return Ok(false);
                };
                if !self.local_sweep_clear(local, &motion.path(), false, margin)? {
                    return Ok(false);
                }
            }
            match self.line_clear(motion) {
                Ok(true) => {}
                Ok(false) => return Ok(false),
                Err(error) if error.kind == PlanErrorKind::CollisionUnresolved => return Ok(false),
                Err(error) => return Err(error),
            }
        }
        Ok(true)
    }

    /// Height along the tool axis above `pose` of a plane all the stock
    /// lies under. The stock lies in its box and in its proven blank, as
    /// [Self::stock_reach] takes it, so turning the part does not raise
    /// the box's corners over a round blank.
    pub(super) fn stock_top(&self, pose: ToolPose) -> f64 {
        self.stock
            .and_then(|stock| stock.source.cylinder_support(pose.tip, pose.axis))
            .unwrap_or_else(|| {
                let corner = self.support_cache.height(self.stock_support, pose);
                self.stock_blank.map_or(corner, |blank| {
                    corner.min(blank.support_from(pose.tip, pose.axis))
                })
            })
    }

    pub(super) fn entry_stock_top(&self, pose: ToolPose) -> f64 {
        let box_height = self.stock_top(pose);
        self.scoped_stock()
            .and_then(|stock| stock.entry_support_height(pose.tip, pose.axis))
            .or_else(|| {
                self.incoming_stock
                    .and_then(|stock| stock.entry_support_height(pose.tip, pose.axis))
            })
            .map_or(box_height, |support| {
                // The lower proposal lies close to the stock boundary. Give
                // the existing air-station certificate a contact-scale reserve.
                let reserve = self.env.tolerance.share(ToleranceStage::Contact);
                box_height.min(support + reserve)
            })
    }

    fn bands_disjoint(
        &self,
        tip_bounds: Aabb3,
        axis: Unit3,
        margin: f64,
        only_noncutting: bool,
    ) -> bool {
        let Some(stock) = self.stock_bounds else {
            return true;
        };
        let a = axis.get();
        // A fixed-axis column has a direct cylinder proof on the stock
        // snapshot. For the non-cutting assembly this works even when
        // the operation has no mesh fallback. A longer withdrawal in air
        // must not be needed to certify the same passage past the wall.
        let axial = self.local_stock.is_some()
            && [Vec3::X, Vec3::Y, Vec3::Z].contains(&a.abs())
            && tip_bounds.extent() * (Vec3::ONE - a.abs()) == Vec3::ZERO;
        let local = self
            .local_stock
            .as_ref()
            .filter(|stock| stock.allows_boundary_fallback() || (only_noncutting && axial));
        let cross = if local.is_some() {
            Vec3::new(a.y.hypot(a.z), a.x.hypot(a.z), a.x.hypot(a.y))
        } else {
            (Vec3::ONE - a * a).max(Vec3::ZERO).sqrt()
        };
        self.bands
            .iter()
            .filter(|band| !only_noncutting || band.role == SegmentRole::NonCutting)
            .all(|band| {
                let lo = a * band.z_low;
                let hi = a * band.z_high;
                let radial = cross * band.r_max + Vec3::splat(margin);
                let centers = Aabb3 {
                    min: tip_bounds.min + lo.min(hi),
                    max: tip_bounds.max + lo.max(hi),
                };
                let solid = Aabb3 {
                    min: centers.min - radial,
                    max: centers.max + radial,
                };
                if !solid.intersects(&stock) {
                    return true;
                }
                // Even with overlapping boxes, the cylindrical band may clear
                // a corner. Project the radius perpendicular to the tool axis
                // onto the separating direction between the two center boxes.
                let gap = (stock.min - centers.max).max(Vec3::ZERO)
                    - (centers.min - stock.max).max(Vec3::ZERO);
                let distance = gap.length();
                if distance > 0.0 && distance.is_finite() {
                    let support = band.r_max * (gap / distance).cross(a).length();
                    let scale = centers
                        .min
                        .abs()
                        .max(centers.max.abs())
                        .max(stock.min.abs())
                        .max(stock.max.abs())
                        .max_element()
                        .max(band.r_max)
                        .max(margin);
                    if distance > support + margin + 64.0 * f64::EPSILON * scale {
                        return true;
                    }
                }
                local.is_some_and(|local| {
                    local.excludes(solid)
                        || axial
                            && self.axial_band_clear(
                                local,
                                tip_bounds,
                                a,
                                *band,
                                margin,
                                MAX_AXIAL_BAND_SPLITS,
                            )
                })
            })
    }

    fn axial_band_clear(
        &self,
        stock: &LocalStock<'_>,
        tip: Aabb3,
        axis: Vec3,
        band: BoundingCylinder,
        margin: f64,
        splits: u8,
    ) -> bool {
        let lo = axis * band.z_low;
        let hi = axis * band.z_high;
        let extension = axis.abs() * margin;
        if stock.excludes_axial_cylinder(
            tip.min + lo.min(hi) - extension,
            tip.max + lo.max(hi) + extension,
            band.r_max + margin,
        ) {
            return true;
        }
        // A bounding cylinder for the entire drill point includes air on
        // either side of its taper. Clip the profile to smaller axial bands
        // to certify the approach into a narrow, previously cut spot.
        let mid = band.z_low.midpoint(band.z_high);
        splits > 0
            && band.z_low < mid
            && mid < band.z_high
            && [(band.z_low, mid), (mid, band.z_high)]
                .into_iter()
                .all(|(low, high)| {
                    self.env
                        .assembly
                        .profile()
                        .bounding_cylinder(low, high)
                        .is_some_and(|piece| {
                            self.axial_band_clear(stock, tip, axis, piece, margin, splits - 1)
                        })
                })
    }

    fn fixed_bands_disjoint(&self, motion: Motion, margin: f64) -> bool {
        let tip = motion.curve.bounds();
        let a = motion.axis.get();
        let cross = Vec3::new(a.y.hypot(a.z), a.x.hypot(a.z), a.x.hypot(a.y));
        self.env.scene.obstacles().all(|obstacle| {
            obstacle.source.bounds().is_none_or(|bounds| {
                let bounds = bounds
                    .expanded(obstacle.required_clearance + obstacle.allowance.max(0.0) + margin);
                !bounds.is_empty()
                    && self.bands.iter().all(|band| {
                        let lo = a * band.z_low;
                        let hi = a * band.z_high;
                        let radial = cross * band.r_max;
                        let swept = Aabb3 {
                            min: tip.min + lo.min(hi) - radial,
                            max: tip.max + lo.max(hi) + radial,
                        };
                        !swept.is_empty() && !swept.expanded(CURVE_EPS).intersects(&bounds)
                    })
            })
        })
    }

    fn above_stock(&self, motion: Motion, margin: f64, only_noncutting: bool) -> bool {
        let origin = motion.start();
        let axis = motion.axis.get();
        let lower_tip = match motion.curve {
            Curve3::Line { .. } => 0.0_f64.min((motion.curve.end() - origin.tip).dot(axis)),
            Curve3::Arc { normal, .. } | Curve3::Helix { normal, .. }
                if normal == motion.axis || normal.get() == -axis =>
            {
                0.0_f64.min((motion.curve.end() - origin.tip).dot(axis)) - 2.0 * CURVE_EPS
            }
            _ => corners(motion.curve.bounds())
                .iter()
                .map(|p| (*p - origin.tip).dot(axis))
                .fold(f64::INFINITY, f64::min),
        };
        let top = self.stock_top(origin) + margin;
        self.bands
            .iter()
            .filter(|band| !only_noncutting || band.role == SegmentRole::NonCutting)
            .all(|band| lower_tip + band.z_low >= top)
    }

    /// Preserve the positive gap chosen for *this* trial. For example a
    /// lateral rapid reserves more than the descent onto an existing cut.
    /// Exact contact restrictions on zero-gap moves are checked on the
    /// chronological path, where the last cutting pose is available.
    fn margin_clear(&self, motion: Motion, cutting: bool, margin: f64) -> bool {
        if margin == 0. || self.proof.is_none() {
            return true;
        }
        let error = self.env.tolerance.share(ToleranceStage::Tessellation);
        let chord = if motion.curve.radius().is_some() {
            error
        } else {
            0.
        };
        let count = motion.curve.segments_for_chord_error(error);
        if count == 0 || count > 100_000 {
            return false;
        }
        let gap = (margin + chord).next_up();
        let mut from = motion.start().tip;
        let length = motion.curve.length();
        let canceled = || self.env.cancellation.is_cancelled();
        let mut budget = chipwise_stockview::proof::Budget::new(1_000_000, 1024 * 1024, &canceled);
        let proof = self.proof.as_ref().expect("checked above");
        // Concurrent candidates can interleave their questions, but each
        // chord sequence consumes its own budget in order.
        let sequence = (count > 1).then(|| proof.clone());
        let proof = sequence.as_ref().unwrap_or(proof);
        (1..=count).all(|i| {
            let to = if i == count {
                motion.end().tip
            } else {
                motion.curve.point_at(length * i as f64 / count as f64)
            };
            let answer = proof.fixed(from, to, motion.axis, cutting, gap, &mut budget);
            from = to;
            matches!(answer, Ok(chipwise_stockview::proof::Clearance::Clear))
        })
    }

    pub(super) fn stock_clear(
        &self,
        motion: Motion,
        cutting: bool,
        margin: f64,
    ) -> Result<bool, PlanError> {
        #[cfg(test)]
        let margin = match (self.test_fault, motion.kind, motion.curve) {
            (
                super::TestFault::IgnoreLinkStock(link),
                MoveKind::Link,
                Curve3::Line { from, to },
            ) if !cutting && link.has_endpoints(from, to) => {
                self.env.cancellation.check(&self.job.op, Stage::Linking)?;
                return Ok(true);
            }
            (
                super::TestFault::IgnoreLinkStockMargin(link),
                MoveKind::Link,
                Curve3::Line { from, to },
            ) if !cutting && link.has_endpoints(from, to) => 0.,
            _ => margin,
        };
        // A move straight along the tool axis whose lower end is over one
        // of this operation's own cuts stays in space the tool has been in.
        // Only a move that may touch stock is granted this way: the walls
        // of the tool's own slot stand at its rim, and a stock model sees
        // a rapid or a link between them as a graze.
        if margin == 0.0
            && motion.kind.is_cutting()
            && motion.kind != MoveKind::Cut
            && let Curve3::Line { from, to } = motion.curve
        {
            let axis = motion.axis.get();
            let travel = to - from;
            let along = travel.dot(axis);
            if (travel - axis * along).length() <= CURVE_EPS
                && self.over_own_cut(if along < 0.0 {
                    motion.end()
                } else {
                    motion.start()
                })
            {
                return Ok(true);
            }
        }
        // Candidate connections often retry the same withdrawal, approach,
        // or axial rapid suffix. Preserve the directed sweep and its exact
        // roles and margin. Bulk cutting chords are checked only once here.
        if self.entry_screen.is_none()
            && motion.kind != MoveKind::Cut
            && let Curve3::Line { from, to } = motion.curve
            && from != to
        {
            self.env.cancellation.check(&self.job.op, Stage::Linking)?;
            return self.stock_certificates.query(
                motion.start(),
                motion.end(),
                cutting,
                margin,
                || self.uncached_stock_clear(motion, cutting, margin),
            );
        }
        self.uncached_stock_clear(motion, cutting, margin)
    }

    fn uncached_stock_clear(
        &self,
        motion: Motion,
        cutting: bool,
        margin: f64,
    ) -> Result<bool, PlanError> {
        if !self.margin_clear(motion, cutting, margin) {
            return Ok(false);
        }
        if self.coarse_stock_enclosure_clear(motion, cutting, margin) {
            return Ok(true);
        }
        if !cutting
            && self.virtual_stock
            && self.stock_bounds.is_some_and(|bounds| {
                [motion.curve.start(), motion.curve.end()]
                    .into_iter()
                    .any(|tip| bounds.contains_point(tip))
            })
        {
            return Ok(false);
        }
        self.stock_sweep(&motion.path(), cutting, margin)
    }

    fn stock_enclosure_clear(&self, motion: Motion, cutting: bool, margin: f64) -> bool {
        self.margin_clear(motion, cutting, margin)
            && self.coarse_stock_enclosure_clear(motion, cutting, margin)
    }

    fn coarse_stock_enclosure_clear(&self, motion: Motion, cutting: bool, margin: f64) -> bool {
        self.above_stock(motion, margin, cutting)
            // The incoming stock can prove a shank orbit clear regardless of
            // which shapes the cutter is authorized to remove from the part.
            || cutting && self.circular_stock_clear(motion, margin)
            || self.bands_disjoint(motion.curve.bounds(), motion.axis, margin, cutting)
    }

    pub(super) fn above_stock_with_shank(&self, motion: Motion) -> bool {
        self.above_stock(motion, 0.0, true)
    }

    fn circular_stock_clear(&self, motion: Motion, margin: f64) -> bool {
        let (Some(stock), Some(stock_bounds)) = (&self.local_stock, self.stock_bounds) else {
            return false;
        };
        let (from, to, center, normal) = match motion.curve {
            Curve3::Arc {
                from,
                to,
                center,
                normal,
            }
            | Curve3::Helix {
                from,
                to,
                center,
                normal,
                ..
            } => (from, to, center, normal),
            Curve3::Line { .. } => return false,
        };
        let axis = motion.axis.get();
        let coordinate = axis.abs().max_position();
        if axis.abs() != Vec3::AXES[coordinate] || normal.get().abs() != axis.abs() {
            return false;
        }
        // Enclose the transverse cutter orbit before adding each neck or
        // shank radius. The nominal circle uses the smaller endpoint radius.
        // The shift of its centre and the affine endpoint residual each
        // contribute at most the radii mismatch, plus coordinate roundoff.
        let a = (from - center).cross(axis).length();
        let b = (to - center).cross(axis).length();
        let guard = 64.0
            * f64::EPSILON
            * (1.0
                + from.abs().max(to.abs()).max(center.abs()).max_element()
                + self.radius
                + margin);
        let radius = a.max(b) + (a - b).abs();
        let bounds = motion.curve.bounds();
        self.bands
            .iter()
            .filter(|band| band.role == SegmentRole::NonCutting)
            .all(|band| {
                let a = band.z_low * axis[coordinate];
                let b = band.z_high * axis[coordinate];
                let mut min = center;
                let mut max = center;
                min[coordinate] = bounds.min[coordinate] + a.min(b) - margin - guard;
                max[coordinate] = bounds.max[coordinate] + a.max(b) + margin + guard;
                max[coordinate] < stock_bounds.min[coordinate]
                    || min[coordinate] > stock_bounds.max[coordinate]
                    || stock.excludes_axial_cylinder(min, max, radius + band.r_max + margin + guard)
            })
    }

    /// Ask the incoming snapshot about the whole swept assembly. An
    /// unresolved probe cannot establish clearance for a candidate move.
    fn local_sweep_clear(
        &self,
        local: &LocalStock<'_>,
        path: &dyn PoseCurve,
        cutting: bool,
        margin: f64,
    ) -> Result<bool, PlanError> {
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        self.count.fetch_add(1, Ordering::Relaxed);
        let probe = chipwise_stockview::swept_stock_probe(
            local.view,
            path,
            self.env.assembly,
            cutting,
            margin,
        );
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        Ok(probe.is_clear())
    }

    fn stock_sweep(
        &self,
        path: &dyn PoseCurve,
        cutting: bool,
        margin: f64,
    ) -> Result<bool, PlanError> {
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        #[cfg(test)]
        let margin = match self.test_fault {
            super::TestFault::IgnoreStock => return Ok(true),
            super::TestFault::IgnoreStockMargin => 0.0,
            _ => margin,
        };
        if let Some(screen) = self.entry_screen {
            // A miss is provisionally clear only for the refusal screen.
            return Ok([0.0, 1.0, 0.5].into_iter().all(|s| {
                !self
                    .fixed
                    .sampled_stock_violation(path.pose(s), cutting, margin, |point| {
                        screen
                            .stock
                            .occupied(point)
                            .is_ok_and(|sample| sample.inside)
                    })
            }));
        }
        // Wall lead approaches and withdrawals run close to stock beside
        // a boss. Where available, test the straight cylinder sweeps on the
        // stock model's own rays, as the prepared-motion audit does.
        if self.options.stock.finish_wall
            && !cutting
            && let Some(local) = &self.local_stock
            && matches!(path.fixed_curve(), Some((Curve3::Line { .. }, _)))
        {
            return self.local_sweep_clear(local, path, false, margin);
        }
        // Read the scoped box cache, the stock's own box certificates, or
        // its boundary mesh. The source identifies the current snapshot.
        let source = if let Some(stock) = self.scoped_stock() {
            SweptSource::Scoped(stock)
        } else if let Some(stock) = self.local_sweep_stock() {
            SweptSource::View(stock)
        } else {
            let fallback = self.fallback_stock(path.pose(0.0).tip)?;
            let Some(stock) = self.stock.or(fallback) else {
                return Ok(false);
            };
            SweptSource::Scenes(stock)
        };
        self.count.fetch_add(1, Ordering::Relaxed);
        let status = chipwise_stockview::swept_stock_status_until(
            source,
            path,
            self.env.assembly,
            cutting,
            SweepOptions {
                // The contact budget is the verifier rather than planner spacing.
                required_margin: margin,
                ..self.sweep()
            },
            Some(self.env.cancellation.flag()),
        );
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        let status = status.map_err(|err| self.contact(path.pose(0.0).tip, err))?;
        if let Some(evaluations) = status.evaluations {
            stats::sweep_evaluations(evaluations);
        }
        // Closed boxes can touch a finished surface that the shank sweeps
        // past. For a straight cut, the same stock can certify the swept
        // bands on its native rays. This checks the shank and holder through
        // the entire motion at the requested margin, including either end.
        if !status.clear
            && cutting
            && !matches!(source, SweptSource::Scenes(_))
            && matches!(path.fixed_curve(), Some((Curve3::Line { .. }, _)))
            && let Some(local) = &self.local_stock
        {
            return self.local_sweep_clear(local, path, true, margin);
        }
        // A bounded stock mesh can enclose air in an already cut column.
        // Only refine a stock-scene refusal. Explicit local clearance keeps
        // its own rejection policy. Prove every band on the same snapshot
        // at the requested margin, including for a fed approach.
        if !status.clear
            && !cutting
            && matches!(source, SweptSource::Scenes(_))
            && !self.options.stock.local_clearance
            && let Some(live) = self.live
            && let Some((from, to, axis)) = super::stock::entry_column(path)
        {
            self.count.fetch_add(1, Ordering::Relaxed);
            let clear = super::stock::column_clear(live.stock, self.bands, from, to, axis, margin);
            self.env.cancellation.check(&self.job.op, Stage::Linking)?;
            return Ok(clear);
        }
        Ok(status.clear)
    }

    fn scoped_stock(&self) -> Option<&LocalStockClearance<'_>> {
        self.local_stock.as_ref().and_then(|stock| stock.scoped)
    }

    fn local_sweep_stock(&self) -> Option<&dyn StockView> {
        self.local_stock
            .as_ref()
            .filter(|stock| !stock.allows_boundary_fallback())
            .map(|stock| stock.view)
    }

    fn fallback_stock(&self, at: Point3) -> Result<Option<&StockScenes<'_>>, PlanError> {
        self.local_stock
            .as_ref()
            .map(|local| {
                local.fallback().map_err(|error| {
                    self.error(
                        at,
                        PlanErrorKind::CollisionUnresolved,
                        &format!("Could not certify incoming stock clearance. {error}"),
                    )
                })
            })
            .transpose()
            .map(Option::flatten)
    }

    fn station_outside_bound(&self, pose: ToolPose, margin: f64) -> bool {
        let bounds = Aabb3::from_points([pose.tip]);
        let z_min = self.bands.iter().map(|band| band.z_low).fold(0.0, f64::min);
        z_min >= self.stock_top(pose) + margin
            || self.bands_disjoint(bounds, pose.axis, margin, false)
    }

    pub(super) fn station_air(&self, pose: ToolPose, margin: f64) -> Result<bool, PlanError> {
        if margin > 0.
            && let Some(proof) = &self.proof
        {
            let canceled = || self.env.cancellation.is_cancelled();
            let mut budget =
                chipwise_stockview::proof::Budget::new(1_000_000, 1024 * 1024, &canceled);
            if !matches!(
                proof.travel(pose.tip, pose.tip, pose.axis, margin, &mut budget),
                Ok(chipwise_stockview::proof::Clearance::Clear)
            ) {
                return Ok(false);
            }
        }
        if self.station_outside_bound(pose, margin) {
            return Ok(true);
        }
        // The walls of the tool's own slot stand at its rim, so only a
        // station asked for with no margin can be granted from the track.
        if margin == 0.0 && self.over_own_cut(pose) {
            return Ok(true);
        }
        if self.virtual_stock
            && self
                .stock_bounds
                .is_some_and(|bound| bound.contains_point(pose.tip))
        {
            return Ok(false);
        }
        let path = LinearMove::new(pose, pose, self.env.assembly)
            .map_err(|e| self.contact(pose.tip, e))?;
        if self.entry_screen.is_some() {
            return self.stock_sweep(&path, false, margin);
        }
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        self.stock_certificates
            .query(pose, pose, false, margin, || {
                // Near a boss many proposed lead starts still sit in
                // material, just above the floor. A point inside the flat
                // cutter can disprove clearance. A miss proves nothing.
                if self.options.stock.finish_wall
                    && let Some(local) = &self.local_stock
                    && let CutterShape::Flat { diameter } = self.env.assembly.cutter().shape()
                {
                    let axis = pose.axis.get();
                    let inset = 0.05_f64
                        .min(diameter / 8.)
                        .min(self.env.assembly.cutter().flute_length() / 2.);
                    let base = pose.tip + axis * inset;
                    if cutter_offsets(axis, diameter / 2. - inset).any(|delta| {
                        local
                            .view
                            .occupied(base + delta)
                            .is_ok_and(|sample| sample.inside)
                    }) {
                        return Ok(false);
                    }
                }
                self.stock_sweep(&path, false, margin)
            })
    }

    pub(super) fn checked(
        &self,
        motion: Motion,
        cutting: bool,
        margin: f64,
    ) -> Result<bool, PlanError> {
        if cutting && !self.authorized(motion, self.material)? {
            return Ok(false);
        }
        self.checked_geometry(motion, cutting, margin)
    }

    fn checked_geometry(
        &self,
        motion: Motion,
        cutting: bool,
        margin: f64,
    ) -> Result<bool, PlanError> {
        if motion.curve.validate(CURVE_EPS).is_err()
            || !self.stock_clear(motion, cutting, margin)?
        {
            return Ok(false);
        }
        if let Some(screen) = self.entry_screen {
            let turns = match motion.curve {
                Curve3::Helix { turns, .. } => turns,
                _ => 0,
            };
            let path = motion.path();
            return Ok(self.sampled_scene_clear(&path, turns)
                && (!cutting
                    || !screen.sweep_cutting_entries
                    || self.fixed_scene_blocked_at(&path)?.is_none()));
        }
        if self.options.transfers.prefer_local_link && self.avoid.is_none() {
            self.certified_line(motion, false)
        } else {
            Ok(self.machine_blocked(motion).is_none() && self.scene_clear(&motion.path())?)
        }
    }

    /// What stops a `motion` that [Self::checked] rejected: the first of its
    /// checks that fails, run again in the same order, with the scene swept
    /// in full so its witness names the obstacle and the tool component.
    /// Only for a motion already rejected; it repeats sweeps that motion
    /// has already spent, so a plan that accepts its moves never runs it.
    pub(super) fn obstacle(
        &self,
        motion: Motion,
        cutting: bool,
        margin: f64,
    ) -> Result<LeadObstacle, PlanError> {
        self.motion_obstacle(motion, cutting, margin, None)
    }

    /// Re-examine the rejected approach only after alternatives are exhausted.
    /// A missing witness must leave the original refusal intact.
    pub(super) fn describe_descent(
        &self,
        error: &mut PlanError,
        from: ToolPose,
        to: ToolPose,
    ) -> Result<(), PlanError> {
        let Some(motion) = super::entry::axial_motion(self, from, to) else {
            return Ok(());
        };
        let Some(attempt) = error.entry_attempt.as_mut() else {
            return Ok(());
        };
        attempt.pose = to;
        attempt.descent = Some([from.tip, to.tip]);
        let obstacle = self.motion_obstacle(motion, false, 0.0, Some(error)).ok();
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        if let Some(attempt) = error.entry_attempt.as_mut() {
            attempt.obstacle = obstacle;
        }
        Ok(())
    }

    fn motion_obstacle(
        &self,
        motion: Motion,
        cutting: bool,
        margin: f64,
        evidence: Option<&mut PlanError>,
    ) -> Result<LeadObstacle, PlanError> {
        use chipwise_contact::ObstacleKind;
        use chipwise_cutter::ComponentKind;

        if motion.curve.validate(CURVE_EPS).is_err() {
            return Ok(LeadObstacle::Unknown);
        }
        if cutting && !self.authorized(motion, self.material)? {
            return Ok(LeadObstacle::Stock);
        }
        if !self.stock_clear(motion, cutting, margin)? {
            if evidence.is_some() {
                return Ok(LeadObstacle::Stock);
            }
            // Only the non-cutting surfaces have to clear stock on a
            // cutting motion. On another, the flutes are what meet it
            // unless the motion still fails with them allowed in.
            return Ok(if cutting || !self.stock_clear(motion, true, margin)? {
                LeadObstacle::Holder
            } else {
                LeadObstacle::Stock
            });
        }
        let path = motion.path();
        let map = |err| self.contact(motion.start().tip, err);
        if let Some(avoid) = &self.avoid
            && let Some(hit) = avoid
                .scenes
                .sweep_hit(self.env.assembly, &path, self.sweep())
                .map_err(map)?
        {
            return Ok(if hit.trim_pass {
                LeadObstacle::Part
            } else {
                LeadObstacle::AvoidZone
            });
        }
        let report = self
            .fixed
            .swept_clearance(&path, self.sweep())
            .map_err(map)?;
        if let SweepStatus::Violation { report, s } = report.status {
            let Some(contact) = report.worst else {
                return Ok(LeadObstacle::Unknown);
            };
            let tool = contact.tool_component == ComponentKind::Cutter;
            let obstacle = match contact.obstacle_kind {
                ObstacleKind::Fixture => LeadObstacle::Workholding,
                ObstacleKind::Machine => LeadObstacle::Machine,
                ObstacleKind::Part if tool => LeadObstacle::Part,
                ObstacleKind::Stock if tool => LeadObstacle::Stock,
                ObstacleKind::Part | ObstacleKind::Stock => LeadObstacle::Holder,
            };
            if let Some(error) = evidence {
                if let Some(attempt) = error.entry_attempt.as_mut() {
                    attempt.pose = path.pose(s);
                }
                error.assembly_contact = Some(Box::new(contact));
            }
            return Ok(obstacle);
        }
        let gouge = SweepOptions {
            tolerance: self.gouge_credit(),
            ..self.sweep()
        };
        let report = self.fixed.swept_gouge(&path, gouge).map_err(map)?;
        Ok(
            if let SweepStatus::Violation { report, s } = report.status {
                if let Some(error) = evidence
                    && let Some(attempt) = error.entry_attempt.as_mut()
                {
                    attempt.pose = path.pose(s);
                    attempt.gouge_at = report.witness_part_point;
                }
                LeadObstacle::Part
            } else {
                LeadObstacle::Unknown
            },
        )
    }

    fn sampled_scene_clear(&self, path: &dyn PoseCurve, turns: u32) -> bool {
        if self
            .fixed
            .sweep_bounds_clear(path, self.env.tolerance.total())
        {
            return true;
        }
        let step = 0.25 / (f64::from(turns) + 1.0);
        [1.0, 1.0 - step, 1.0 - 2.0 * step, 1.0 - 3.0 * step, 0.0]
            .into_iter()
            .all(|s| !self.fixed.sampled_violation(path.pose(s)))
    }

    /// Reserve downstream deviation around the analytic pose curve so exact
    /// spline and chordal execution share the same clearance certificate.
    pub(super) fn spline_clear(&self, curve: CubicSpline, axis: Unit3) -> Result<bool, PlanError> {
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        let path = SplinePoseCurve::new(curve, axis);
        let at = path.pose(0.0).tip;
        let tolerance = self.env.tolerance;
        let lever = self.env.assembly.reach();
        let scale = (self.radius / if lever > 0.0 { lever } else { 1.0 }).max(1.0);
        let reserve = tolerance.share(ToleranceStage::Tessellation)
            + scale
                * (tolerance.share(ToleranceStage::Orientation)
                    + tolerance.share(ToleranceStage::Post));
        let stock_margin = self.travel_margin(self.options.stock.margin) + reserve;
        if self.proof.is_some() {
            let Ok(line) = curve.linearize(tolerance.share(ToleranceStage::Tessellation)) else {
                return Ok(false);
            };
            for pair in line.points.windows(2) {
                if let Some(motion) = Motion::line(pair[0], pair[1], axis, MoveKind::Link)
                    && !self.margin_clear(
                        motion,
                        false,
                        (stock_margin + line.deviation_mm).next_up(),
                    )
                {
                    return Ok(false);
                }
            }
        }
        if !self.bands_disjoint(path.bounds(), axis, stock_margin, false)
            && (self.virtual_stock || !self.stock_sweep(&path, false, stock_margin)?)
        {
            return Ok(false);
        }
        if self.machine_spline(&path).is_some() {
            return Ok(false);
        }
        let options = SweepOptions {
            required_margin: reserve,
            ..self.sweep()
        };
        let map = |err| self.contact(at, err);
        if let Some(avoid) = &self.avoid
            && let Some(hit) = avoid
                .scenes
                .sweep_hit(self.env.assembly, &path, options)
                .map_err(map)?
        {
            avoid.record(hit);
            return Ok(false);
        }
        self.count.fetch_add(1, Ordering::Relaxed);
        let checker = ClearanceChecker::new(
            self.env.scene,
            self.env.assembly,
            SweepOptions {
                // Gouge certificates allow a penetration of up to the
                // contact tolerance. Debit it for this air transition.
                required_margin: reserve + options.tolerance,
                ..options
            },
        )
        .map_err(map)?;
        Ok(checker.sweep_bounds_clear(&path, 0.0) || checker.move_clear(&path))
    }

    pub(super) fn path(
        &self,
        motions: &[Motion],
        scope: super::limits::Scope<'_>,
    ) -> Result<bool, PlanError> {
        let cutting = true;
        let margin = 0.0;
        // Both the swept-box shortcut and the batched checker can
        // bypass individual checks. Neither establishes cutting scope.
        if scope.active() {
            for &motion in motions {
                if !self.authorized(motion, scope)? {
                    return Ok(false);
                }
            }
        }
        let stock_clear = motions.len() >= 4
            && self.scoped_stock().is_some()
            && motions.iter().all(|motion| motion.axis == motions[0].axis)
            && self.swept_box_clear(
                motions
                    .iter()
                    .map(|motion| motion.curve.bounds())
                    .reduce(|a, b| a.union(&b)),
                motions[0].axis,
                cutting,
                margin,
            );
        if motions.len() >= 4 && self.options.transfers.prefer_local_link && self.avoid.is_none() {
            return self.batched_path(motions, cutting, margin, stock_clear);
        }
        let check = |motion: &Motion| {
            if stock_clear {
                Ok(motion.curve.validate(CURVE_EPS).is_ok()
                    && self.machine_blocked(*motion).is_none()
                    && self.scene_clear(&motion.path())?)
            } else {
                self.checked_geometry(*motion, cutting, margin)
            }
        };
        if motions.len() < 4 {
            for motion in motions {
                if !check(motion)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        // Collect in execution order so a worker's completion order has no
        // effect on which diagnostic or candidate the caller sees.
        let results: Vec<_> = if stats::enabled() {
            motions
                .par_iter()
                .map(|motion| stats::measure(true, || check(motion)))
                .collect::<Vec<_>>()
                .into_iter()
                .map(|(result, work)| {
                    stats::record(|total| total.merge(work));
                    result
                })
                .collect()
        } else {
            motions.par_iter().map(check).collect()
        };
        for result in results {
            if !result? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn batched_path(
        &self,
        motions: &[Motion],
        cutting: bool,
        margin: f64,
        stock_clear: bool,
    ) -> Result<bool, PlanError> {
        let enabled = stats::enabled();
        let stock: Vec<_> = motions
            .par_iter()
            .map(|motion| {
                stats::measure(enabled, || {
                    if motion.curve.validate(CURVE_EPS).is_err() {
                        return Ok(false);
                    }
                    if !stock_clear && !self.stock_clear(*motion, cutting, margin)? {
                        return Ok(false);
                    }
                    self.env.cancellation.check(&self.job.op, Stage::Linking)?;
                    Ok(true)
                })
            })
            .collect();
        let mut results = Vec::with_capacity(motions.len());
        let mut pending = Vec::new();
        for (&motion, (ready, work)) in motions.iter().zip(stock) {
            stats::record(|total| total.merge(work));
            let key = LineCertificates::key(motion);
            let ready = match ready {
                Ok(true) if self.machine_blocked(motion).is_some() => Ok(false),
                ready => ready,
            };
            if matches!(ready, Ok(true))
                && !key.is_some_and(|key| self.line_certificates.contains(key))
            {
                pending.push((results.len(), motion.path(), key));
            }
            results.push(ready);
        }
        let paths: Vec<_> = pending.iter().map(|(_, path, _)| path).collect();
        let checked = self.fixed_scene_batch(&paths);
        for ((index, _, key), (outcome, work)) in pending.into_iter().zip(checked) {
            stats::record(|total| total.merge(work));
            results[index] = outcome.map(|blocked| blocked.is_none());
            if matches!(results[index], Ok(true))
                && let Some(key) = key
            {
                self.certify(key);
            }
        }
        for result in results {
            if !result? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn fixed_scene_batch(
        &self,
        paths: &[&FixedAxisCurve],
    ) -> Vec<(Result<Option<Point3>, PlanError>, PlanWork)> {
        let tolerance = self.env.tolerance.total();
        let mut results = Vec::with_capacity(paths.len());
        let mut pending = Vec::new();
        for (index, &path) in paths.iter().enumerate() {
            let bounded = self.fixed.sweep_bounds_clear(path, tolerance);
            if !bounded {
                pending.push((index, path));
            }
            results.push((
                Ok(None),
                PlanWork {
                    bounded_path_checks: usize::from(bounded),
                    ..PlanWork::default()
                },
            ));
        }
        let paths: Vec<_> = pending.iter().map(|&(_, path)| path).collect();
        let checked = scene_sweeps(
            self.env.scene,
            self.env.assembly,
            &paths,
            self.sweep(),
            tolerance,
        );
        for ((index, path), (outcome, work)) in pending.into_iter().zip(checked) {
            self.count.fetch_add(
                work.swept_checks + usize::from(outcome.is_err()),
                Ordering::Relaxed,
            );
            results[index] = (
                outcome
                    .map(|block| block.map(|block| path.pose(block.parameter()).tip))
                    .map_err(|error| self.contact(path.pose(0.0).tip, error)),
                work,
            );
        }
        results
    }

    // A single swept enclosure can certify the stock side of a fixed-axis
    // batch. Keep the per-motion narrow-phase fallback and scene checks.
    fn swept_box_clear(
        &self,
        tips: Option<Aabb3>,
        axis: Unit3,
        cutting: bool,
        margin: f64,
    ) -> bool {
        let (Some(tips), Some(stock)) = (tips, self.scoped_stock()) else {
            return false;
        };
        if !tips.min.is_finite() || !tips.max.is_finite() {
            return false;
        }
        let axis = axis.get();
        let cross = Vec3::new(
            axis.y.hypot(axis.z),
            axis.x.hypot(axis.z),
            axis.x.hypot(axis.y),
        );
        self.count.fetch_add(1, Ordering::Relaxed);
        self.bands
            .iter()
            .filter(|band| !cutting || band.role == SegmentRole::NonCutting)
            .all(|band| {
                let low = axis * band.z_low;
                let high = axis * band.z_high;
                let pad = 128.0
                    * f64::EPSILON
                    * (1.0
                        + tips.min.abs().max(tips.max.abs()).max_element()
                        + band.z_low.abs().max(band.z_high.abs())
                        + band.r_max);
                let r = cross * band.r_max + Vec3::splat(margin + pad);
                stock.excludes_box(Aabb3 {
                    min: tips.min + low.min(high) - r,
                    max: tips.max + low.max(high) + r,
                })
            })
    }

    /// The moves that withdraw the tool from `from` to `to`. Where `from`
    /// ends a cut they are held out of the part as an entry is, unless
    /// only the cut's own tolerance lets the tool leave at all.
    pub(super) fn release(
        &self,
        from: ToolPose,
        to: ToolPose,
        cut_here: bool,
        kind: MoveKind,
    ) -> Result<Option<Vec<Motion>>, PlanError> {
        if !cut_here {
            return self.release_checked(from, to, cut_here, kind);
        }
        self.entry_held.store(false, Ordering::Relaxed);
        let held = self.joining(&[from], || self.release_checked(from, to, cut_here, kind))?;
        if held.is_none() && self.entry_held.swap(false, Ordering::Relaxed) {
            return self.release_checked(from, to, cut_here, kind);
        }
        Ok(held)
    }

    fn release_checked(
        &self,
        from: ToolPose,
        to: ToolPose,
        cut_here: bool,
        kind: MoveKind,
    ) -> Result<Option<Vec<Motion>>, PlanError> {
        let Some(motion) = Motion::line(from.tip, to.tip, from.axis, kind) else {
            return Ok(Some(Vec::new()));
        };
        let withdrawal = |near_kind| {
            if kind == MoveKind::Retract {
                // A stock probe adds a gap even when the whole column is
                // already air. Require the full rapid proof (assembly,
                // fixtures, machine and stock margin) to eliminate it.
                if !self.virtual_stock && self.stock_bounds.is_some() && self.air_rapid(motion)? {
                    return Ok(vec![Motion {
                        kind: MoveKind::Rapid,
                        ..motion
                    }]);
                }
                let clear = self.axial_breakpoint(from, to, true)?;
                Ok([
                    Motion::line(from.tip, clear.tip, from.axis, near_kind),
                    Motion::line(clear.tip, to.tip, from.axis, MoveKind::Rapid),
                ]
                .into_iter()
                .flatten()
                .collect())
            } else {
                Ok(vec![Motion {
                    kind: near_kind,
                    ..motion
                }])
            }
        };
        let margin = self.options.stock.margin;
        if self.stock_enclosure_clear(motion, false, margin) {
            return self
                .line_clear(motion)?
                .then(|| withdrawal(kind))
                .transpose();
        }

        // Below the flute end, withdrawing a monotonically widening cutter
        // axially stays inside the terminal cutting envelope. Replay can
        // still leave material there, for example when a changing tool axis
        // is approximated over the last cut interval. Feed out through the
        // possible engagement and only traverse once above stock.
        let cutter = self.env.assembly.cutter();
        let ordinary = matches!(
            cutter.shape(),
            CutterShape::Flat { .. }
                | CutterShape::Ball { .. }
                | CutterShape::Bull { .. }
                | CutterShape::Drill { .. }
                | CutterShape::Chamfer { .. }
                | CutterShape::TaperedFlat { .. }
                | CutterShape::TaperedBall { .. }
        );
        let d = to.tip - from.tip;
        let axial = d.dot(from.axis.get());
        let is_withdrawal = axial > 0.0 && (d - from.axis.get() * axial).length() <= 1e-10 * axial;
        let stock_top = self.stock_top(from);
        let leaving_cut = cut_here && is_withdrawal;
        let travel_gap = leaving_cut
            && ordinary
            && self.withdrawal_above_flutes_is_clear(from, stock_top, margin)
            && self.stock_clear(motion, true, margin)?;
        // A fed exit may start closer than the travel margin. For a solid
        // that widens through the top of the stock, every section swept by
        // the rising tool was occupied at the end of the cut. Still check
        // the entire non-cutting assembly against live stock as for a cut.
        // This proof says nothing about fixtures or permission to rapid.
        let inside_cut = leaving_cut
            && !travel_gap
            && self.env.assembly.profile().widens_upward_to(stock_top)
            && self.uncached_stock_clear(motion, true, 0.0)?;
        if travel_gap || inside_cut {
            if !self.line_clear(motion)? {
                return Ok(None);
            }
            // Either withdrawal reaches the same pose. A refusal screen
            // only needs to retain the possibility of the fed withdrawal.
            if self.entry_screen.is_some() {
                return Ok(Some(vec![motion]));
            }
            if kind == MoveKind::Retract {
                return Ok(Some(withdrawal(MoveKind::Lead)?));
            }
            // The terminal pose can clear the actual stock even when its
            // enclosure overlaps the cutter. Reserve the downstream motion
            // error before treating this near-stock withdrawal as non-cutting.
            // Lowering measures orientation at the tool reach. Expand both
            // budgets to cover the furthest point of the assembly.
            let execution_margin = self.motion_execution_margin();
            let clear_rapid = if self
                .local_stock
                .as_ref()
                .is_some_and(LocalStock::allows_boundary_fallback)
            {
                self.stock_enclosure_clear(motion, false, execution_margin)
            } else {
                let tip_in_air = self
                    .stock
                    .is_some_and(|stock| !stock.source.contains(from.tip))
                    || self.scoped_stock().map_or_else(
                        || {
                            self.local_sweep_stock().is_some_and(|stock| {
                                stock.occupied(from.tip).is_ok_and(|point| !point.inside)
                            })
                        },
                        |stock| stock.point_is_air(from.tip),
                    );
                tip_in_air && self.stock_clear(motion, false, execution_margin)?
            };
            if travel_gap && clear_rapid {
                return Ok(Some(vec![motion]));
            }
            let rise = (stock_top + margin + 4.0 * CURVE_EPS).max(0.0);
            let continuity = validation_options(self.env).continuity;
            // Keep a valid fed withdrawal if the split would leave a move
            // below canonical coordinate resolution at either endpoint.
            let clear = if rise <= continuity || rise >= axial - continuity {
                to
            } else {
                raised(from, rise)
            };
            let lead = Motion::line(from.tip, clear.tip, from.axis, MoveKind::Lead);
            let traverse = Motion::line(clear.tip, to.tip, from.axis, kind);
            if let Some(traverse) = traverse
                && !self.stock_clear(traverse, false, margin)?
            {
                return Ok(None);
            }
            return Ok(Some(lead.into_iter().chain(traverse).collect()));
        }

        (self.stock_clear(motion, false, margin)? && self.line_clear(motion)?)
            .then(|| withdrawal(kind))
            .transpose()
    }

    /// Whether a pose is in space this operation's own cuts have already
    /// swept: on an earlier straight cut or straight above it, with a tool
    /// that gets no narrower upward. See [CutTrack].
    pub(super) fn over_own_cut(&self, pose: ToolPose) -> bool {
        let profile = self.env.assembly.profile();
        self.cut_track.covers(pose) && profile.widens_upward_to(profile.z_range().1)
    }

    fn motion_execution_margin(&self) -> f64 {
        let reach = self.env.assembly.reach();
        let scale = (self.radius / if reach > 0.0 { reach } else { 1.0 }).max(1.0);
        let tolerance = self.env.tolerance;
        scale
            * (tolerance.share(ToleranceStage::Orientation) + tolerance.share(ToleranceStage::Post))
    }

    /// Find a stock-clear axial suffix for rapid travel. The caller checks the scene.
    pub(super) fn rapid_axial_breakpoint(
        &self,
        near: ToolPose,
        far: ToolPose,
    ) -> Result<ToolPose, PlanError> {
        let length = near.tip.distance(far.tip);
        let margin = self.approach_travel_margin();
        let pose = |distance| ToolPose {
            tip: near.tip.lerp(far.tip, distance / length),
            ..near
        };
        // The breakpoint only shortens a fed move that is already certified.
        // A suffix the stock model cannot certify, for example over the
        // incoming-stock boundary budget, stays fed.
        let suffix_clear =
            |pose: ToolPose| match Motion::line(pose.tip, far.tip, near.axis, MoveKind::Rapid) {
                Some(motion) if motion.curve.validate(CURVE_EPS).is_ok() => {
                    match self.stock_clear(motion, false, margin) {
                        Err(error) if error.kind == PlanErrorKind::CollisionUnresolved => Ok(false),
                        result => result,
                    }
                }
                _ => Ok(false),
            };
        if !length.is_finite() || length <= CURVE_EPS {
            return Ok(far);
        }
        // Search near the cut first. A prepared surface can be close to the
        // tip even when the stock's global support is far along the tool axis.
        // None means no suffix short of `far` was certified.
        let search = |suffix_clear: &dyn Fn(ToolPose) -> Result<bool, PlanError>| {
            if suffix_clear(near)? {
                return Ok(Some(near));
            }
            let mut blocked = 0.0;
            let mut clear = length;
            let mut breakpoint = None;
            let mut distance = margin.max(AXIAL_CLEARANCE_RESOLUTION_MM);
            while distance < length {
                let trial = pose(distance);
                if suffix_clear(trial)? {
                    clear = distance;
                    breakpoint = Some(trial);
                    break;
                }
                blocked = distance;
                distance *= 2.0;
            }
            while clear - blocked > AXIAL_CLEARANCE_RESOLUTION_MM {
                let distance = blocked.midpoint(clear);
                if distance == blocked || distance == clear {
                    break;
                }
                let trial = pose(distance);
                if suffix_clear(trial)? {
                    clear = distance;
                    breakpoint = Some(trial);
                } else {
                    blocked = distance;
                }
            }
            Ok::<_, PlanError>(breakpoint)
        };
        // A dexel certificate is sound but can be unresolved where the
        // boundary mesh would still certify, for example next to a just-cut
        // plane. Treating unresolved as blocked can only raise the
        // breakpoint, so search the dexel model first and fall back to the
        // mesh only when it certifies no suffix at all.
        if let Some(local) = &self.local_stock {
            let dexel_clear = |pose: ToolPose| {
                Ok(
                    match Motion::line(pose.tip, far.tip, near.axis, MoveKind::Rapid) {
                        Some(motion) if motion.curve.validate(CURVE_EPS).is_ok() => {
                            self.stock_enclosure_clear(motion, false, margin)
                                || self.margin_clear(motion, false, margin)
                                    && swept_stock_status(
                                        SweptSource::View(local.view),
                                        &motion.path(),
                                        self.env.assembly,
                                        false,
                                        SweepOptions {
                                            required_margin: margin,
                                            ..self.sweep()
                                        },
                                    )
                                    .is_ok_and(|status| status.clear)
                        }
                        _ => false,
                    },
                )
            };
            if let Some(breakpoint) = search(&dexel_clear)? {
                return Ok(breakpoint);
            }
        }
        Ok(search(&suffix_clear)?.unwrap_or(far))
    }

    /// Height of the live stock above a tip pose within `radius` of its
    /// axis, clear of the stock margin. `None` without a height field.
    pub(super) fn live_top(&self, pose: ToolPose, radius: f64) -> Option<f64> {
        self.live?
            .top_over_disc(pose.tip, pose.axis, radius + self.options.stock.margin)
    }

    /// As [Self::live_top] under the cutter moved by `travel` from a pose.
    pub(super) fn live_run(&self, from: ToolPose, travel: Vec3, radius: f64) -> Option<f64> {
        self.live?.top_over_run(
            from.tip,
            from.tip + travel,
            from.axis,
            radius + self.options.stock.margin,
        )
    }

    /// The height above a live stock top where a proposed move changes
    /// from rapid to feed.
    pub(super) fn live_reserve(&self) -> f64 {
        self.approach_travel_margin() + AXIAL_PROBE_GAP_MM
    }

    /// The margin a non-cutting approach keeps from the stock beside and under it.
    pub(super) fn approach_travel_margin(&self) -> f64 {
        self.travel_margin(
            self.options
                .stock
                .margin
                .max(self.motion_execution_margin()),
        )
    }

    /// Breakpoint for two-stage axial moves. With rapids allowed inside the
    /// stock bound, search the stock sweep. Otherwise propose a height from a
    /// cheap occupancy probe and, when `prove` is set, prove the rapid part.
    /// An unproved height is only a proposal for the caller to check.
    pub(super) fn axial_breakpoint(
        &self,
        near: ToolPose,
        far: ToolPose,
        prove: bool,
    ) -> Result<ToolPose, PlanError> {
        if self.options.stock.allow_rapids_inside_stock_bound {
            return self.rapid_axial_breakpoint(near, far);
        }
        // Without a stock model there is no stock under the tool to read,
        // only an enclosing box that grows when the part is turned. Keep
        // the move whole, as the enclosure alone would have it.
        if self.virtual_stock {
            return Ok(far);
        }
        let length = near.tip.distance(far.tip);
        if !length.is_finite() || length <= CURVE_EPS {
            return Ok(far);
        }
        let axis = (far.tip - near.tip) / length;
        // Columns under the cutter rim, sampled up the move. Material the
        // samples miss is caught by the proof or by the caller's checks.
        let radius = self.env.assembly.cutter().profile().max_radius();
        let offsets: Vec<Vec3> = cutter_offsets(axis, radius).collect();
        let step = AXIAL_PROBE_STEP_MM.max(length / AXIAL_PROBE_STEPS);
        let levels = (length / step).ceil() as usize;
        let points = || -> Vec<Point3> {
            (0..=levels)
                .flat_map(|level| {
                    let height = (level as f64 * step).min(length);
                    offsets
                        .iter()
                        .map(move |offset| near.tip + axis * height + *offset)
                })
                .collect()
        };
        // The live stock under the whole cutter, where it has a height field
        // along this move.
        let live = (near.axis.get().dot(axis) >= 1.0 - 1e-9)
            .then(|| self.live_top(near, radius))
            .flatten();
        let stock = live.map_or_else(
            || {
                let mut top = None;
                // Without a stock model to probe, propose the lowest height
                // and let the proof decide.
                let probe = self
                    .local_sweep_stock()
                    .or(self.incoming_stock)
                    .map_or_else(Vec::new, |stock| stock.occupied_batch(&points()));
                for (index, occupancy) in probe.into_iter().enumerate() {
                    // Outside the stock model's domain is not stock. The proof,
                    // or the caller's checks, still sweep the result.
                    if matches!(occupancy, Ok(occupancy) if occupancy.inside) {
                        top = Some(index / offsets.len());
                    }
                }
                top.map_or(0.0, |level| (level as f64 + 1.0) * step)
            },
            |top| top.max(0.0),
        );
        let margin = self.approach_travel_margin();
        let distance = stock + margin + AXIAL_PROBE_GAP_MM;
        if distance >= length - AXIAL_CLEARANCE_RESOLUTION_MM {
            return Ok(far);
        }
        let pose = |distance: f64| ToolPose {
            tip: near.tip + axis * distance,
            ..near
        };
        if !prove {
            return Ok(pose(distance));
        }
        let along_tool = near.axis.get().dot(axis) >= 1.0 - 1e-9;
        // Whether the rest of the move from `distance` clears stock by the
        // margin.
        let proved = |distance: f64| -> Result<bool, PlanError> {
            let trial = pose(distance);
            if let Some(motion) = Motion::line(trial.tip, far.tip, trial.axis, MoveKind::Rapid)
                && !self.margin_clear(motion, false, margin)
            {
                return Ok(false);
            }
            // The plane argument covers a move along the tool axis away
            // from the tip. Any other move is swept in full.
            if !along_tool {
                return Ok(self.prove_rapid(trial, far.tip, margin)?.tip == trial.tip);
            }
            // The assembly lies on the holder side of the plane through its
            // tip normal to its axis. Once the original stock is at least
            // the margin behind that plane, the rest of the move is clear
            // without a sweep.
            let rest = length - distance;
            let separated = self
                .stock_reach(trial.tip, near.axis)
                .map_or(rest, |reach| reach + margin);
            let swept = separated.min(rest);
            Ok(swept <= 0.0
                || self
                    .prove_rapid(trial, trial.tip + axis * swept, margin)?
                    .tip
                    == trial.tip)
        };
        if proved(distance)? {
            return Ok(pose(distance));
        }
        // The height read missed what stops the rapid, such as stock that
        // stands within the margin beside the cutter and not under it.
        // Look for the lowest height the rapid can come down to.
        let (mut blocked, mut clear) = (distance, length);
        for _ in 0..AXIAL_PROOF_HALVINGS {
            let middle = 0.5 * (blocked + clear);
            if length - middle <= AXIAL_CLEARANCE_RESOLUTION_MM {
                break;
            }
            if proved(middle)? {
                clear = middle;
            } else {
                blocked = middle;
            }
        }
        Ok(if clear < length { pose(clear) } else { far })
    }

    /// The trial pose when the rapid from it to `to` clears stock by the
    /// margin, else a pose at `to`.
    fn prove_rapid(&self, trial: ToolPose, to: Point3, margin: f64) -> Result<ToolPose, PlanError> {
        let clear = match Motion::line(trial.tip, to, trial.axis, MoveKind::Rapid) {
            Some(motion) if motion.curve.validate(CURVE_EPS).is_ok() => {
                match self.stock_clear(motion, false, margin) {
                    Err(error) if error.kind == PlanErrorKind::CollisionUnresolved => false,
                    result => result?,
                }
            }
            _ => false,
        };
        Ok(if clear {
            trial
        } else {
            ToolPose { tip: to, ..trial }
        })
    }

    pub(super) fn withdrawal_above_flutes_is_clear(
        &self,
        from: ToolPose,
        stock_top: f64,
        margin: f64,
    ) -> bool {
        let cutter = self.env.assembly.cutter();
        let flute = cutter.flute_length();
        if flute > self.env.assembly.profile().z_range().1 || flute > self.env.assembly.stickout() {
            return false;
        }
        if stock_top + margin < flute {
            return true;
        }
        let Some(stock) = self.local_stock.as_ref() else {
            return false;
        };
        // Stock elsewhere can keep the blank's global enclosure high after
        // facing. Look for material above the flute end only over the
        // terminal cutter's footprint. The full cutter radius also covers
        // a relieved neck that might be narrower than the flutes.
        let axis = from.axis.get();
        let bottom = from.tip + axis * (flute - margin);
        let top = from.tip + axis * (stock_top + margin);
        let radius = cutter.profile().max_radius() + margin;
        if self.scoped_stock().is_some()
            && stock.excludes_axial_cylinder(bottom.min(top), bottom.max(top), radius)
        {
            return true;
        }
        let radial = Vec3::new(
            axis.y.hypot(axis.z),
            axis.x.hypot(axis.z),
            axis.x.hypot(axis.y),
        ) * radius;
        stock.excludes(Aabb3 {
            min: bottom.min(top) - radial,
            max: bottom.max(top) + radial,
        })
    }

    pub(super) fn explicit_links_clear(&self, pass: &ResolvedPass) -> Result<bool, PlanError> {
        if pass
            .samples
            .iter()
            .skip(1)
            .all(|sample| sample.kind.is_cutting())
        {
            return Ok(true);
        }
        // A retrace is usable only after the identical line has been cut in
        // this piece. The current stock snapshot predates those cuts.
        let mut cut_chords = BTreeSet::new();
        let mut planes = BTreeMap::new();
        let flat_radius = match self.env.assembly.cutter().shape() {
            CutterShape::Flat { diameter } if self.options.stock.margin == 0.0 => {
                Some(diameter / 2.0)
            }
            _ => None,
        };
        for (index, pair) in pass.samples.windows(2).enumerate() {
            let [from, to] = [at(&pair[0]), at(&pair[1])];
            let curve = resolved_curve(pass, index, pair);
            let chord = (from.axis == to.axis
                && from.tip != to.tip
                && pair[1].tag.compensation == CompensationSide::Off
                && curve
                    == (Curve3::Line {
                        from: from.tip,
                        to: to.tip,
                    }))
            .then(|| line_key(from.tip, to.tip, from.axis));
            let plane = flat_radius.zip(chord).and_then(|(radius, _)| {
                ((from.axis == Unit3::Z || from.axis == -Unit3::Z) && from.tip.z == to.tip.z)
                    .then(|| ((from.axis == Unit3::Z, from.tip.z.to_bits()), radius))
            });
            if pair[1].kind.is_cutting() {
                if let Some(chord) = chord {
                    cut_chords.insert(chord);
                }
                if let Some((plane, radius)) = plane {
                    planes
                        .entry(plane)
                        .or_insert_with(|| {
                            ClearedPlane::new(radius).with_stock_bound(self.stock_bounds.map(
                                |bounds| chipwise_geom::Aabb2 {
                                    min: bounds.min.truncate(),
                                    max: bounds.max.truncate(),
                                },
                            ))
                        })
                        .cut(from.tip.truncate(), to.tip.truncate());
                }
                continue;
            }
            if pair[1].kind == MoveKind::Rapid && self.rapid_meets_stock(&curve) {
                return Ok(false);
            }
            if from.axis == to.axis {
                let motion = Motion {
                    axis: from.axis,
                    curve,
                    kind: pair[1].kind,
                };
                let retrace = motion.kind == MoveKind::Link
                    && pair[1].feed != Feed::Rapid
                    && chord.is_some_and(|key| cut_chords.contains(&key));
                let covered = motion.kind == MoveKind::Link
                    && pair[1].feed != Feed::Rapid
                    && (retrace
                        || plane.is_some_and(|(key, _)| {
                            planes.get(&key).is_some_and(|footprint| {
                                footprint.contains(from.tip.truncate(), to.tip.truncate())
                            })
                        }));
                // A resolver-checked retrace already cleared the fixed scene
                // as a cut or a link. Match the exact swept line and require
                // the prior cutting move here to certify stock in this piece.
                // A cleared plane's footprint certifies stock only: the
                // shank and holder over it still meet the fixed scene.
                let fixed_certified = retrace && self.scene_checked && self.avoid.is_none();
                if curve.length() == 0.0
                    || (!covered
                        && !self.stock_clear(
                            motion,
                            false,
                            self.travel_margin(self.options.stock.margin),
                        )?)
                    || (!fixed_certified && !self.line_clear(motion)?)
                {
                    return Ok(false);
                }
            } else if !self.pivot(from, to)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn cut_stock_clear(&self, pass: &ResolvedPass) -> Result<bool, PlanError> {
        let Some(bounds) = self.stock_bounds else {
            return Ok(true);
        };
        if (self.scoped_stock().is_some() || self.local_sweep_stock().is_some())
            && !pass.curves.is_empty()
            || pass
                .curves
                .iter()
                .any(|curve| !matches!(curve, Curve3::Line { .. }))
        {
            return self.curve_stock_clear(pass, bounds);
        }
        if self.linear_cut_enclosed(pass, bounds) {
            return Ok(true);
        }
        let poses: Vec<_> = pass.samples.iter().map(at).collect();
        let path = PolylineMove::new(&poses, self.env.assembly)
            .map_err(|e| self.contact(poses[0].tip, e))?;
        if self.stock_sweep(&path, true, 0.0)? {
            return Ok(true);
        }
        // A long pass can exhaust a single local stock query.
        if self.scoped_stock().is_none() {
            return Ok(false);
        }
        let axis = poses[0].axis;
        if poses.iter().any(|pose| pose.axis != axis) {
            // Keep the original interpolated poses and assembly travel
            // bounds. Dyadic endpoints meet exactly, even inside a chord.
            // Use the usual bounded sweep partition, only once.
            let count = piece_count(&path).next_power_of_two();
            if count == 1 {
                return Ok(false);
            }
            for piece in Piece::split(&path, count) {
                if !self.stock_sweep(&piece, true, 0.0)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        // A fixed-axis sweep can use individual straight line certificates.
        let mut checked = false;
        for motion in poses
            .windows(2)
            .filter_map(|pair| Motion::line(pair[0].tip, pair[1].tip, axis, MoveKind::Cut))
        {
            if !self.stock_clear(motion, true, 0.0)? {
                return Ok(false);
            }
            checked = true;
        }
        Ok(checked)
    }

    /// Where the shank and holder cannot be certified clear of the stock on
    /// the cutting moves of `spans`, the first of which is span `first` of
    /// the linked path. Each such move gets one finding, at the earliest
    /// stretch of it the same certificate refuses. A piece whose moves all
    /// certify one by one has none.
    pub(super) fn cut_stock_findings(
        &self,
        spans: &[Span],
        first: usize,
    ) -> Result<Vec<PathCollision>, PlanError> {
        let mut found = Vec::new();
        for (offset, span) in spans.iter().enumerate() {
            let mut record = |item: usize,
                              curve: &dyn PoseCurve,
                              clear: &dyn Fn(f64, f64) -> Result<Option<bool>, PlanError>|
             -> Result<(), PlanError> {
                let fraction = self.first_unverified(curve, clear)?;
                let at = curve.pose(fraction).tip;
                // The refusal a strict link gives this cut, kept where it applies.
                let mut refusal = self.error(
                    at,
                    PlanErrorKind::CollisionUnresolved,
                    "Could not verify shank and holder clearance from remaining stock here.",
                );
                refusal.link_refusal = Some(LinkRefusal::CutStockClearance);
                found.push(PathCollision::refused(
                    first + offset,
                    item,
                    fraction,
                    at,
                    &refusal,
                ));
                Ok(())
            };
            match span {
                Span::ConstantAxis { axis, moves } => {
                    for (item, movement) in moves.iter().enumerate() {
                        let motion = Motion {
                            axis: *axis,
                            curve: movement.curve,
                            kind: movement.kind,
                        };
                        if motion.kind.is_cutting() && !self.stock_clear(motion, true, 0.0)? {
                            // Each stretch is the exact part of the line, arc
                            // or helix, checked as the whole move was.
                            let clear = |a: f64, b: f64| {
                                sub_curve(motion.curve, a, b)
                                    .map(|curve| {
                                        self.stock_clear(Motion { curve, ..motion }, true, 0.0)
                                    })
                                    .transpose()
                            };
                            record(item, &motion.path(), &clear)?;
                        }
                    }
                }
                Span::Simultaneous { samples, .. } => {
                    for (index, pair) in samples.windows(2).enumerate() {
                        if !pair[1].kind.is_cutting() {
                            continue;
                        }
                        let path = LinearMove::new(at(&pair[0]), at(&pair[1]), self.env.assembly)
                            .map_err(|error| self.contact(pair[0].tip, error))?;
                        if !self.stock_sweep(&path, true, 0.0)? {
                            // The tip line and the axis's great circle restrict
                            // to the same motion between any two of its poses.
                            let clear = |a: f64, b: f64| {
                                let (from, to) = (path.pose(a), path.pose(b));
                                let stretch = LinearMove::new(from, to, self.env.assembly)
                                    .map_err(|error| self.contact(from.tip, error))?;
                                self.stock_sweep(&stretch, true, 0.0).map(Some)
                            };
                            record(index + 1, &path, &clear)?;
                        }
                    }
                }
                Span::Spline {
                    kind, curve, axis, ..
                } if kind.is_cutting() => {
                    let path = SplinePoseCurve::new(*curve, *axis);
                    if !self.stock_sweep(&path, true, 0.0)? {
                        let clear = |a: f64, b: f64| {
                            self.stock_sweep(&Piece::between(&path, a, b), true, 0.0)
                                .map(Some)
                        };
                        record(0, &path, &clear)?;
                    }
                }
                _ => {}
            }
        }
        Ok(found)
    }

    /// The middle of the earliest stretch of a refused move that the stock
    /// certificate still refuses, halving it until the tool moves no more
    /// than the tolerance over it or both its halves certify. `clear` checks
    /// the move between two of its parameters, or is `None` where that
    /// stretch is too short to stand as a move of its own.
    fn first_unverified(
        &self,
        curve: &dyn PoseCurve,
        clear: &dyn Fn(f64, f64) -> Result<Option<bool>, PlanError>,
    ) -> Result<f64, PlanError> {
        let tolerance = self.env.tolerance.total();
        let (mut a, mut b) = (0.0_f64, 1.0_f64);
        while b - a > f64::EPSILON && curve.displacement_bound(a, b) > tolerance {
            let middle = a.midpoint(b);
            match clear(a, middle)? {
                Some(false) => b = middle,
                Some(true) if clear(middle, b)? == Some(false) => a = middle,
                _ => break,
            }
        }
        Ok(a.midpoint(b))
    }

    fn linear_cut_enclosed(&self, pass: &ResolvedPass, bounds: Aabb3) -> bool {
        let samples = &pass.samples;
        if !Aabb3::from_points(samples.iter().map(|s| s.tip))
            .expanded(self.radius)
            .intersects(&bounds)
        {
            return true;
        }
        samples.windows(2).all(|pair| {
            pair[0].axis == pair[1].axis && {
                Motion::line(pair[0].tip, pair[1].tip, pair[0].axis, MoveKind::Cut).is_some_and(
                    |m| {
                        self.above_stock(m, 0.0, true)
                            || self.bands_disjoint(m.curve.bounds(), m.axis, 0.0, true)
                    },
                )
            }
        })
    }

    // Earlier pieces must not have a separate stock failure that the
    // entry screen would hide. Use only the normal linker's enclosure proof.
    pub(super) fn cut_enclosed(&self, pass: &ResolvedPass) -> bool {
        let Some(bounds) = self.stock_bounds else {
            return true;
        };
        if pass
            .curves
            .iter()
            .all(|curve| matches!(curve, Curve3::Line { .. }))
        {
            return self.linear_cut_enclosed(pass, bounds);
        }
        pass.curves
            .iter()
            .zip(pass.samples.windows(2))
            .all(|(&curve, pair)| {
                !curve.bounds().expanded(self.radius).intersects(&bounds)
                    || self.stock_enclosure_clear(
                        Motion {
                            axis: pair[0].axis,
                            curve,
                            kind: pair[1].kind,
                        },
                        true,
                        0.0,
                    )
            })
    }

    fn curve_stock_clear(&self, pass: &ResolvedPass, bounds: Aabb3) -> Result<bool, PlanError> {
        // Most fixed-axis cutting passes keep the shank and holder above
        // the blank for the entire pass. Project its tips onto the axis
        // once before falling back to individual swept stock checks.
        if let Some(first) = pass.samples.first()
            && [Vec3::X, Vec3::Y, Vec3::Z].contains(&first.axis.get().abs())
        {
            let origin = at(first);
            let axis = origin.axis.get();
            let top = self.stock_top(origin);
            let noncutting_start = self
                .bands
                .iter()
                .filter(|band| band.role == SegmentRole::NonCutting)
                .map(|band| band.z_low)
                .fold(f64::INFINITY, f64::min);
            let scale = bounds
                .min
                .abs()
                .max(bounds.max.abs())
                .max(origin.tip.abs())
                .max_element()
                .max(self.radius);
            if pass
                .curves
                .iter()
                .zip(pass.samples.windows(2))
                .all(|(curve, pair)| {
                    if !pair[1].kind.is_cutting() {
                        return true;
                    }
                    if pair[0].axis != origin.axis || pair[1].axis != origin.axis {
                        return false;
                    }
                    let center_scale = match *curve {
                        Curve3::Line { .. } => 0.0,
                        Curve3::Arc { center, normal, .. }
                        | Curve3::Helix { center, normal, .. }
                            if normal == origin.axis || normal.get() == -axis =>
                        {
                            center.abs().max_element()
                        }
                        _ => return false,
                    };
                    let scale = scale
                        .max(center_scale)
                        .max(curve.start().abs().max(curve.end().abs()).max_element());
                    let pad = 4.0 * CURVE_EPS + 128.0 * f64::EPSILON * scale;
                    let from = (curve.start() - origin.tip).dot(axis);
                    let to = (curve.end() - origin.tip).dot(axis);
                    from.min(to) + noncutting_start - top > pad
                })
            {
                return Ok(true);
            }
        }
        for (&curve, pair) in pass.curves.iter().zip(pass.samples.windows(2)) {
            if !pair[1].kind.is_cutting()
                || !curve.bounds().expanded(self.radius).intersects(&bounds)
            {
                continue;
            }
            let [from, to] = [at(&pair[0]), at(&pair[1])];
            let clear = if from.axis == to.axis {
                self.stock_clear(
                    Motion {
                        axis: from.axis,
                        curve,
                        kind: pair[1].kind,
                    },
                    true,
                    0.0,
                )?
            } else {
                let motion = LinearMove::new(from, to, self.env.assembly)
                    .map_err(|e| self.contact(from.tip, e))?;
                self.stock_sweep(&motion, true, 0.0)?
            };
            if !clear {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// A fed cut inside one pass may engage stock. Check the machine and
    /// sweep the whole assembly against the fixed scene and avoid zones.
    pub(super) fn join_clear(&self, from: ToolPose, to: ToolPose) -> Result<bool, PlanError> {
        if from.axis.angle_to(&to.axis) >= std::f64::consts::PI - ANGULAR_EPS {
            return Ok(false);
        }
        if self.machine_pose_change(from, to).is_some() {
            return Ok(false);
        }
        let motion =
            LinearMove::new(from, to, self.env.assembly).map_err(|e| self.contact(from.tip, e))?;
        self.scene_clear(&motion)
    }

    pub(super) fn pivot(&self, from: ToolPose, to: ToolPose) -> Result<bool, PlanError> {
        if from.axis.angle_to(&to.axis) >= std::f64::consts::PI - ANGULAR_EPS {
            return Ok(false);
        }
        let motion =
            LinearMove::new(from, to, self.env.assembly).map_err(|e| self.contact(from.tip, e))?;
        Ok(self.varying_stock_clear(&motion, [from.tip, to.tip])?
            && self.machine_pose_change(from, to).is_none()
            && self.scene_clear(&motion)?)
    }

    /// The midpoint posture, expanded by the maximum travel of every
    /// assembly point to either end of the interval, encloses the motion.
    /// Subdivision only tightens that envelope on the same curve.
    fn varying_margin_clear(&self, path: &dyn PoseCurve, gap: f64) -> bool {
        use chipwise_stockview::proof::{Budget, Clearance};
        let Some(proof) = &self.proof else {
            return true;
        };
        if path
            .covered_radius()
            .is_some_and(|r| r < self.env.assembly.reach())
        {
            return false;
        }
        let canceled = || self.env.cancellation.is_cancelled();
        let mut budget = Budget::new(1_000_000, 1024 * 1024, &canceled);
        // Keep this candidate's successive subdivisions on one branch.
        let proof = proof.clone();
        let mut todo = vec![(0_f64, 1_f64, 0)];
        while let Some((a, b, depth)) = todo.pop() {
            let mid = a.midpoint(b);
            let pose = path.pose(mid);
            let reach = path
                .displacement_bound(a, mid)
                .max(path.displacement_bound(mid, b));
            let margin = (gap + reach).next_up();
            match proof.travel(pose.tip, pose.tip, pose.axis, margin, &mut budget) {
                Ok(Clearance::Clear) => {}
                Ok(_) if depth < 16 => {
                    todo.push((mid, b, depth + 1));
                    todo.push((a, mid, depth + 1));
                }
                _ => return false,
            }
        }
        true
    }

    fn varying_stock_clear(
        &self,
        path: &dyn PoseCurve,
        points: [Point3; 2],
    ) -> Result<bool, PlanError> {
        if !self.varying_margin_clear(path, self.options.stock.margin) {
            return Ok(false);
        }
        if self.stock_bounds.is_none_or(|bounds| {
            !Aabb3::from_points(points)
                .expanded(self.radius + self.options.stock.margin)
                .intersects(&bounds)
        }) {
            return Ok(true);
        }
        self.stock_sweep(path, false, self.options.stock.margin)
    }

    /// Certify a rigid turn about the rotary: against stock, the fixed scene
    /// and the machine, along the turn itself rather than with the 2R ball
    /// a reorientation at a station needs.
    pub(super) fn turn(&self, turn: &Turn) -> Result<bool, PlanError> {
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        let poses = turn.poses(TURN_STEP);
        if let Some(obstacles) = self.machine_provider() {
            stats::record(|work| work.machine_chord_checks += 1);
            let seed = self.machine.seed_or(poses[0]);
            if self
                .machine_found(obstacles.path_hit_from(seed, &poses))
                .is_some()
            {
                return Ok(false);
            }
        }
        let margin = self.travel_margin(self.options.stock.margin);
        if !self.varying_margin_clear(turn, margin) {
            return Ok(false);
        }
        let swept = turn.bounds(TURN_STEP).expanded(margin);
        if self
            .stock_bounds
            .is_some_and(|bounds| swept.intersects(&bounds))
            && !self.stock_sweep(turn, false, margin)?
        {
            return Ok(false);
        }
        self.scene_clear(turn)
    }

    pub(super) fn park(&self, pose: ToolPose) -> Result<bool, PlanError> {
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        let map = |err| self.contact(pose.tip, err);
        let samples = [(pose.tip, pose.axis), (pose.tip, pose.axis)];
        // Every occupied point of every orientation is at most 2R from
        // a matching material point in the parked pose. Only the fixed
        // obstacle clearance matters here, even if a machine winds.
        let travel = [4.0 * self.radius];
        // A point on the rotated assembly is within 2R of the same material
        // point at this station. A margin of 2R certifies every orientation.
        if let Some(avoid) = &self.avoid {
            let avoid_options = SweepOptions {
                required_margin: 2.0 * self.radius,
                ..self.sweep()
            };
            if let Some(hit) = avoid
                .scenes
                .pose_hit(self.env.assembly, pose, avoid_options)
                .map_err(map)?
            {
                avoid.record(hit);
                return Ok(false);
            }
        }
        self.count.fetch_add(1, Ordering::Relaxed);
        stats::record(|work| work.bounded_path_checks += 1);
        if self.fixed.path_clear(&samples, &travel).is_err() {
            return Ok(false);
        }
        let margin = self.travel_margin(self.options.stock.margin);
        if let Some(proof) = &self.proof {
            let canceled = || self.env.cancellation.is_cancelled();
            let mut budget =
                chipwise_stockview::proof::Budget::new(1_000_000, 1024 * 1024, &canceled);
            if !proof.park(pose.tip, (self.radius + margin).next_up(), &mut budget) {
                return Ok(false);
            }
        }
        if self
            .stock_bounds
            .is_none_or(|b| !b.expanded(self.radius + margin).contains_point(pose.tip))
        {
            return Ok(true);
        }
        let parked = Aabb3::from_points([pose.tip]).expanded(self.radius + margin + CURVE_EPS);
        if let Some(stock) = self.scoped_stock() {
            return Ok(stock.excludes_box(parked));
        }
        if let Some(stock) = self.local_sweep_stock() {
            return Ok(stock.proves_clear(&Region::Box(parked), 0.0));
        }
        let fallback = self.fallback_stock(pose.tip)?;
        let Some(stock) = self.stock.or(fallback) else {
            return Ok(false);
        };
        self.count.fetch_add(1, Ordering::Relaxed);
        let checker = ClearanceChecker::new(
            &stock.solid,
            self.env.assembly,
            SweepOptions {
                required_margin: margin,
                ..self.sweep()
            },
        )
        .map_err(map)?;
        stats::record(|work| work.bounded_path_checks += 1);
        Ok(checker.path_clear(&samples, &travel).is_ok())
    }
}

fn blocked_at<R>(path: &dyn PoseCurve, status: SweepStatus<R>) -> Option<Point3> {
    let parameter = match status {
        SweepStatus::Clear => return None,
        SweepStatus::Violation { s, .. } => s,
        SweepStatus::Unknown { s_range: [lo, hi] } => lo.midpoint(hi),
    };
    Some(path.pose(parameter).tip)
}

/// Whether `curve` meets `bounds` cut down to `blank`, the region a stock
/// with that box and proven enclosure can occupy. Without a blank, the box.
/// A circular curve is taken as its chords with `chord_error`.
fn meets_stock_bound(
    bounds: Aabb3,
    blank: Option<StockBlank>,
    curve: &Curve3,
    chord_error: f64,
) -> bool {
    let reach = curve.bounds();
    let scale = [reach.min, reach.max, bounds.min, bounds.max]
        .map(|p| p.abs().max_element())
        .into_iter()
        .fold(0.0, f64::max);
    let roundoff = 64.0 * f64::EPSILON * scale;
    if !bounds.expanded(roundoff).intersects(&reach) {
        return false;
    }
    let Some(blank) = blank else { return true };
    // Pad both enclosures so their clipped spans overlap wherever the
    // original curve meets both. Lines need only coordinate roundoff.
    let line = matches!(curve, Curve3::Line { .. });
    let pad = roundoff + if line { 0.0 } else { chord_error };
    let boxed = StockBlank::Box(bounds.expanded(pad));
    let blank = blank.expanded(pad);
    let intersects = |from, to| {
        boxed
            .segment_span(from, to)
            .zip(blank.segment_span(from, to))
            .is_some_and(|([a, b], [c, d])| a.max(c) <= b.min(d))
    };
    if let Curve3::Line { from, to } = *curve {
        return intersects(from, to);
    }
    // Bound work for an optional rapid. Keep the feed if the requested
    // error cannot be certified within the link motion budget.
    if !(1..=MAX_MACHINE_CHORDS as usize).contains(&curve.segments_for_chord_error(chord_error)) {
        return true;
    }
    let points = curve.flatten(chord_error);
    points.len() < 2 || points.windows(2).any(|pair| intersects(pair[0], pair[1]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{Part, PointIn, Rigid, glam::DQuat};

    #[test]
    fn an_axial_descent_at_ramp_feed_is_a_plunge_in_the_tool_frame() {
        let start = Point3::new(1.0, -3.0, 4.0);
        for axis in [Unit3::Z, Unit3::new(Vec3::new(-3., 2., 1.)).unwrap()] {
            let end = start - axis.get() * 7.0;
            let kind = |to| {
                Motion::line(start, to, axis, MoveKind::Ramp)
                    .unwrap()
                    .movement_kind()
            };
            assert_eq!(kind(end), MoveKind::Plunge);
            assert_eq!(kind(end + 0.01 * Vec3::X), MoveKind::Ramp);
        }
    }

    /// The box of a cylinder of radius `radius` from `start` to `end`, as
    /// the linker reads it from the stock.
    fn cylinder(start: Point3, end: Point3, radius: f64) -> (Aabb3, StockBlank) {
        let axis = (end - start).normalize();
        let spread = (Vec3::ONE - axis * axis).max(Vec3::ZERO).sqrt() * radius;
        (
            Aabb3 {
                min: start.min(end) - spread,
                max: start.max(end) + spread,
            },
            StockBlank::Cylinder { start, end, radius },
        )
    }

    #[test]
    fn a_box_and_its_blank_give_one_stock_support_from_any_tip() {
        let steps = [-1.0, -0.37, 0.0, 0.21, 1.0];
        let axes: Vec<_> = steps
            .iter()
            .flat_map(|&x| steps.iter().flat_map(move |&y| steps.map(|z| [x, y, z])))
            .filter_map(|v| Unit3::new(Vec3::from_array(v)))
            .collect();
        let aabb = |min: [f64; 3], max: [f64; 3]| Aabb3 {
            min: Point3::from_array(min),
            max: Point3::from_array(max),
        };
        // Near the origin, far from it, and thin along two axes.
        let boxes = [
            aabb([1.0e12; 3], [1.0e12 + 0.125, 1.0e12 + 0.25, 1.0e12 + 0.5]),
            aabb([1.0, -3.0, -1.5], [5.0, 4.5, 0.0]),
            aabb([-1234.567, 890.125, -45.3], [-1180.01, 905.7, 12.9]),
            aabb([0.1, 0.2, 0.3], [0.10001, 70.0, 0.3000001]),
        ];
        let grow = 0.25;
        for bounds in boxes {
            let blank = StockBlank::Box(bounds);
            let [exact, grown] = [SupportCache::default(), SupportCache::default()];
            let points = corners(bounds);
            let sampled = corners(bounds.expanded(grow));
            let tips = [Vec3::ZERO, Vec3::new(3.7, -11.2, 0.4), Vec3::splat(-2.0e4)]
                .map(|offset| bounds.center() + offset);
            for axis in &axes {
                // Each tip reads the corner cached for the axis by the first.
                for tip in tips {
                    let pose = ToolPose { tip, axis: *axis };
                    let height = exact.height(&points, pose);
                    let farthest = points
                        .iter()
                        .map(|corner| (*corner - tip).dot(axis.get()))
                        .fold(f64::NEG_INFINITY, f64::max);
                    assert_eq!(height, farthest);
                    assert_eq!(height, blank.support_from(tip, *axis));
                    // A box sampled wider stands that much higher, which
                    // the blank still bounds.
                    let wider = grown.height(&sampled, pose) - height;
                    let reach = grow * axis.get().abs().element_sum();
                    assert!(wider > 0.0);
                    assert!((wider - reach).abs() < 1e-9 * (1.0 + tip.abs().max_element()));
                }
            }
        }
    }

    #[test]
    fn a_rapid_meets_the_round_blank_and_not_the_air_of_its_box_under_any_rotation() {
        const RADIUS: f64 = 1.5;
        const TOP: f64 = 0.25;
        let line = |from, to| Curve3::Line { from, to };
        // Counterclockwise from one unit direction to another.
        let arc = |center: Point3, radius: f64, from: [f64; 2], to: [f64; 2]| Curve3::Arc {
            from: center + Vec3::new(from[0], from[1], 0.0) * radius,
            to: center + Vec3::new(to[0], to[1], 0.0) * radius,
            center,
            normal: Unit3::Z,
        };
        let (bounds, blank) = cylinder(-Vec3::Z, Vec3::Z, RADIUS);
        let clear = arc(Point3::ZERO, RADIUS + 0.05, [0.8, 0.6], [-0.6, -0.8]);
        assert!(meets_stock_bound(bounds, Some(blank), &clear, 1e-18));
        let diagonal = Vec3::new(1.0, 1.0, 0.0).normalize();
        let tiny = 1e-9;
        // Each case in the upright frame of an upright cylinder from z=-0.6
        // to TOP, with whether it meets the blank.
        let cases = [
            // Up out of the box's corner air, where it once met the box.
            (line(diagonal * 1.6, diagonal * 1.6 + Vec3::Z * 6.0), false),
            // Up past the rim at the tolerance, both ways along it.
            (
                line(
                    diagonal * (RADIUS + tiny),
                    diagonal * (RADIUS + tiny) + Vec3::Z * 6.0,
                ),
                false,
            ),
            (
                line(
                    diagonal * (RADIUS + tiny) + Vec3::Z * 6.0,
                    diagonal * (RADIUS + tiny),
                ),
                false,
            ),
            (
                line(diagonal * RADIUS, diagonal * RADIUS + Vec3::Z * 6.0),
                true,
            ),
            // Across, tangent to the side, and just clear of it.
            (
                line(
                    Point3::new(-3.0, RADIUS, 0.0),
                    Point3::new(3.0, RADIUS, 0.0),
                ),
                true,
            ),
            (
                line(
                    Point3::new(-3.0, RADIUS + tiny, 0.0),
                    Point3::new(3.0, RADIUS + tiny, 0.0),
                ),
                false,
            ),
            // Over the end cap, touching it, and just above it.
            (
                line(Point3::new(-3.0, 0.0, TOP), Point3::new(3.0, 0.0, TOP)),
                true,
            ),
            (
                line(
                    Point3::new(-3.0, 0.0, TOP + tiny),
                    Point3::new(3.0, 0.0, TOP + tiny),
                ),
                false,
            ),
            // Through the middle, though both ends are in the air.
            (
                line(Point3::new(-3.0, -3.0, 0.0), Point3::new(3.0, 3.0, 0.0)),
                true,
            ),
            // A chord through the corner air of the box that stops short
            // of the blank, and one that reaches it at its end.
            (line(diagonal * 2.0, diagonal * 1.6), false),
            (line(diagonal * 2.0, diagonal * RADIUS), true),
            // Arcs round the rim, clear by more than the chord error, and
            // one whose middle dips into the blank between clear ends.
            (
                arc(Point3::ZERO, RADIUS + 0.05, [0.8, 0.6], [-0.6, -0.8]),
                false,
            ),
            (
                arc(Point3::new(0.0, 3.2, 0.0), 1.75, [-0.6, -0.8], [0.6, -0.8]),
                true,
            ),
        ];
        let chord_error = 0.01;
        for rotation in [
            DQuat::IDENTITY,
            DQuat::from_rotation_z(40_f64.to_radians())
                * DQuat::from_rotation_x(25_f64.to_radians()),
            DQuat::from_rotation_y(90_f64.to_radians()),
            DQuat::from_axis_angle(Vec3::new(1.0, -2.0, 0.5).normalize(), 2.3),
        ] {
            let turn =
                Rigid::<Part, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
            let (bounds, blank) = cylinder(
                turn.apply_point(PointIn::new(Point3::new(0.0, 0.0, -0.6)))
                    .into_inner(),
                turn.apply_point(PointIn::new(Point3::new(0.0, 0.0, TOP)))
                    .into_inner(),
                RADIUS,
            );
            for (index, (curve, meets)) in cases.iter().enumerate() {
                let curve = curve.transformed(&turn);
                for curve in [curve, curve.reversed()] {
                    assert_eq!(
                        meets_stock_bound(bounds, Some(blank), &curve, chord_error),
                        *meets,
                        "case {index} under {rotation:?}"
                    );
                    // The box alone is never less strict than the blank.
                    assert!(!*meets || meets_stock_bound(bounds, None, &curve, chord_error));
                }
            }
        }
        // The box alone sends the first case to feed upright as well.
        let (bounds, _) = cylinder(
            Point3::new(0.0, 0.0, -0.6),
            Point3::new(0.0, 0.0, TOP),
            RADIUS,
        );
        assert!(meets_stock_bound(bounds, None, &cases[0].0, chord_error));
    }

    #[test]
    fn a_rapid_meets_only_the_stock_in_both_its_box_and_its_blank() {
        // A box narrower than the blank, as a scoped stock gives, keeps
        // rapids out of their overlap only.
        let (_, blank) = cylinder(Point3::ZERO, Point3::new(0.0, 0.0, 1.0), 2.0);
        let scoped = Aabb3 {
            min: Point3::new(-1.0, -1.0, 0.0),
            max: Point3::new(1.0, 1.0, 1.0),
        };
        let line = |x: f64| Curve3::Line {
            from: Point3::new(x, -3.0, 0.5),
            to: Point3::new(x, 3.0, 0.5),
        };
        assert!(meets_stock_bound(scoped, Some(blank), &line(0.5), 0.01));
        // In the blank but beside the box.
        assert!(!meets_stock_bound(scoped, Some(blank), &line(1.5), 0.01));
        // A box blank is its own box.
        let block = StockBlank::Box(scoped);
        for x in [-1.0, 1.0] {
            assert!(meets_stock_bound(scoped, Some(block), &line(x), 0.01));
        }
        assert!(!meets_stock_bound(
            scoped,
            Some(block),
            &line(1.0 + 1e-9),
            0.01
        ));
    }

    #[test]
    fn stock_certificate_keeps_direction_roles_and_margin() {
        let cache = StockCertificates::default();
        let from = ToolPose {
            tip: Point3::ZERO,
            axis: Unit3::Z,
        };
        let to = ToolPose {
            tip: Point3::Z,
            ..from
        };
        assert!(cache.query(from, to, true, 0.0, || Ok(true)).unwrap());
        for (start, end, cutting, margin) in [
            (to, from, true, 0.0),
            (from, to, false, 0.0),
            (from, to, true, 0.1),
        ] {
            assert!(
                !cache
                    .query(start, end, cutting, margin, || Ok(false))
                    .unwrap()
            );
            assert!(
                !cache
                    .query(start, end, cutting, margin, || unreachable!())
                    .unwrap()
            );
        }
        assert!(cache.query(from, to, true, 0.0, || unreachable!()).unwrap());
        assert_eq!(cache.hits(), 4);
    }
}

#[cfg(test)]
mod interrupt;
