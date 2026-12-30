mod band;
mod columns;

pub use band::{BandObservation, CuttingBand};

use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use chipwise_contact::{
    ContactError, PoseCurve, SweepOptions, SweepStatus, ToolPose, swept_clearance_status_until,
};
use chipwise_cutter::{Assembly, BoundingCylinder, Profile, ProfileSegment, SegmentRole};
use chipwise_geom::{Aabb3, Curve3, Point2, Point3, Seg2, Unit3, Vec3};
use serde::Serialize;

use crate::{Presence, Region, StockScenes, StockView};

const MAX_BOXES: usize = 8_192;
const MIN_CELL: f64 = 0.0125;
const MIN_FINISH_CELL: f64 = MIN_CELL / 4.0;
const MOTION_CELL: f64 = 0.05;
const MAX_CACHED_BOXES: usize = 16_384;
const MAX_ABOVE_INTERVALS: usize = 64;
/// Axial rise per unit length, and sine of an arc's tilt off the axis, below
/// which a fixed-axis line or arc is swept whole.
const LEVEL_TOLERANCE: f64 = 1e-6;

/// Whether the stock proves a box empty: the one question every swept check
/// asks of it, cell by cell. The cells are already grown to cover their own
/// faces; the probe grows a box once more for the same reason, which only
/// makes a proof harder by a few units in the last place.
fn box_is_clear(stock: &dyn StockView, bounds: Aabb3) -> bool {
    stock.proves_clear(&Region::Box(bounds), 0.0)
}

/// One swept question of the stock, asked whole: [swept_stock_clear],
/// [swept_stock_probe](crate::swept_stock_probe), [swept_stock_above], or
/// the first or last through a [LocalStockClearance]. A view can answer it
/// in one piece through [StockView::swept].
#[derive(Clone, Copy)]
pub struct SweptQuery<'a> {
    path: &'a dyn PoseCurve,
    kind: Kind<&'a Profile>,
    /// The cache the question was asked through. Its verdicts are those of
    /// the snapshot of the view it was made on.
    scope: Option<&'a LocalStockClearance<'a>>,
}

#[derive(Clone, Copy)]
enum Kind<T> {
    Clear { tool: T, cutting: bool, margin: f64 },
    Probe { tool: T, cutting: bool, margin: f64 },
    Above { height: f64, radius: f64 },
}

/// The answer to a [SweptQuery], of the kind it asked.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum SweptAnswer {
    Clear(bool),
    Probe(Presence),
    Above(StockAbove),
}

// An answer of another kind than the question, which no view gives, proves
// nothing.
impl SweptAnswer {
    fn clear(self) -> bool {
        self == Self::Clear(true)
    }

    pub(super) fn presence(self) -> Presence {
        match self {
            Self::Probe(presence) => presence,
            _ => Presence::Unknown,
        }
    }

    fn above(self) -> StockAbove {
        match self {
            Self::Above(above) => above,
            _ => StockAbove::Unresolved,
        }
    }
}

// A wrapper can share an address with the stock it wraps. Only the
// original call path establishes that a box read went through the wrapper.
#[derive(Clone, Copy)]
enum Reader {
    Direct,
    Delegated,
}

impl<'a> SweptQuery<'a> {
    fn new(path: &'a dyn PoseCurve, kind: Kind<&'a Profile>) -> Self {
        Self {
            path,
            kind,
            scope: None,
        }
    }

    pub(super) fn probe(
        path: &'a dyn PoseCurve,
        tool: &'a Profile,
        cutting: bool,
        margin: f64,
    ) -> Self {
        Self::new(
            path,
            Kind::Probe {
                tool,
                cutting,
                margin,
            },
        )
    }

    /// Delegate through another view of this same immutable snapshot.
    /// A scoped query can reuse the original snapshot’s cached bounds and
    /// box answers. To query different stock use [Self::owned] first.
    pub fn ask_same_snapshot(&self, stock: &dyn StockView) -> SweptAnswer {
        stock
            .swept(self)
            .unwrap_or_else(|| self.answer(stock, Reader::Delegated))
    }

    /// The answer read from the box certificates of `stock`, a view of the
    /// snapshot the scope caches.
    fn answer(&self, stock: &dyn StockView, reader: Reader) -> SweptAnswer {
        let bounds = || match self.scope {
            Some(scope) => Some(scope.bounds),
            None => stock.material_bounds(),
        };
        let excludes = |bounds: Aabb3| match self.scope {
            Some(scope) => scope.cached_box(stock, bounds, reader),
            None => box_is_clear(stock, bounds),
        };
        match self.kind {
            // A stock with no material left has nothing to meet.
            Kind::Clear {
                tool,
                cutting,
                margin,
            } => SweptAnswer::Clear(bounds().is_none_or(|bounds| {
                swept_clear(stock, bounds, self.path, tool, cutting, margin, excludes)
            })),
            Kind::Probe {
                tool,
                cutting,
                margin,
            } => SweptAnswer::Probe(super::probe_sweep::presence(
                stock, self.path, tool, cutting, margin,
            )),
            // With no material left there is no enclosure to measure a top from.
            Kind::Above { height, radius } => {
                SweptAnswer::Above(bounds().map_or(StockAbove::Unresolved, |bounds| {
                    swept_above(stock, bounds, self.path, height, radius, excludes)
                }))
            }
        }
    }

    /// This question with its own motion and tool, to ask of another
    /// snapshot. `None` when the motion cannot be kept whole.
    pub fn owned(&self) -> Option<OwnedSweptQuery> {
        let (path, path_bytes) = self.path.owned()?;
        let (kind, tool_bytes) = match self.kind {
            Kind::Clear {
                tool,
                cutting,
                margin,
            } => (
                Kind::Clear {
                    tool: tool.clone(),
                    cutting,
                    margin,
                },
                tool.retained_bytes(),
            ),
            Kind::Probe {
                tool,
                cutting,
                margin,
            } => (
                Kind::Probe {
                    tool: tool.clone(),
                    cutting,
                    margin,
                },
                tool.retained_bytes(),
            ),
            Kind::Above { height, radius } => (Kind::Above { height, radius }, 0),
        };
        Some(OwnedSweptQuery {
            path,
            kind,
            bytes: size_of::<OwnedSweptQuery>()
                .saturating_add(path_bytes)
                .saturating_add(tool_bytes),
        })
    }
}

/// A [SweptQuery] that owns its motion and tool. Asked of a snapshot, it
/// runs the whole sweep there, with the snapshot's own material bounds and
/// box budget, and no cache.
pub struct OwnedSweptQuery {
    path: Box<dyn PoseCurve>,
    kind: Kind<Profile>,
    bytes: usize,
}

impl OwnedSweptQuery {
    pub fn ask(&self, stock: &dyn StockView) -> SweptAnswer {
        let kind = match &self.kind {
            Kind::Clear {
                tool,
                cutting,
                margin,
            } => Kind::Clear {
                tool,
                cutting: *cutting,
                margin: *margin,
            },
            Kind::Probe {
                tool,
                cutting,
                margin,
            } => Kind::Probe {
                tool,
                cutting: *cutting,
                margin: *margin,
            },
            Kind::Above { height, radius } => Kind::Above {
                height: *height,
                radius: *radius,
            },
        };
        SweptQuery::new(&*self.path, kind).ask_same_snapshot(stock)
    }

    /// Whether the answer reads the cutting history as well as the
    /// material: the stock above a cut does.
    pub fn reads_cutting_history(&self) -> bool {
        matches!(self.kind, Kind::Above { .. })
    }

    /// The bytes kept, the motion's and the tool's included.
    pub fn retained_bytes(&self) -> usize {
        self.bytes
    }
}

/// Bounded cache of exact clearance queries for one immutable stock snapshot.
/// The scope affects caching only. Every query outside it still checks stock.
pub struct LocalStockClearance<'a> {
    stock: &'a dyn StockView,
    bounds: Aabb3,
    scope: Aabb3,
    boxes: Mutex<BoxCache>,
    outside_scope: AtomicUsize,
}

#[derive(Default)]
struct BoxCache {
    /// Each verdict, and whether the view the cache was made on gave it.
    exclusions: HashMap<([u64; 3], [u64; 3]), (bool, bool)>,
    hits: usize,
    misses: usize,
}

/// Work performed by the local clearance source since construction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalClearanceStats {
    pub cache_hits: usize,
    pub cache_misses: usize,
    pub outside_scope: usize,
}

impl<'a> LocalStockClearance<'a> {
    /// Prepare local queries on a stock that has material. `None` for a
    /// stock with none left.
    pub fn new(stock: &'a dyn StockView, scope: Aabb3) -> Option<Self> {
        Some(Self {
            stock,
            bounds: stock.material_bounds()?,
            scope,
            boxes: Mutex::default(),
            outside_scope: AtomicUsize::new(0),
        })
    }

    /// The full stock enclosure used by approach and rapid checks.
    pub fn bounds(&self) -> Aabb3 {
        self.bounds
    }

    /// Initial-blank height for proposing an entry before checking its sweep.
    pub fn entry_support_height(&self, origin: Point3, axis: Unit3) -> Option<f64> {
        self.stock.entry_support_height(origin, axis)
    }

    /// Test occupancy at a single point in this snapshot.
    pub fn point_is_air(&self, point: Point3) -> bool {
        self.stock
            .occupied(point)
            .is_ok_and(|sample| !sample.inside)
    }

    /// Prove a padded box is empty using the source stock's own certificate.
    pub fn excludes_box(&self, bounds: Aabb3) -> bool {
        self.cached_box(self.stock, bounds, Reader::Direct)
    }

    /// [Self::excludes_box] asked of `stock`, a view of the same snapshot.
    /// A verdict cached through another view is asked of the cache's own
    /// view again before that view gives it, so a view that records its
    /// questions sees every verdict it answers with.
    fn cached_box(&self, stock: &dyn StockView, bounds: Aabb3, reader: Reader) -> bool {
        if !self.scope.contains_point(bounds.min) || !self.scope.contains_point(bounds.max) {
            self.outside_scope.fetch_add(1, Ordering::Relaxed);
            return box_is_clear(stock, bounds);
        }
        let own = matches!(reader, Reader::Direct);
        let key = (
            bounds.min.to_array().map(f64::to_bits),
            bounds.max.to_array().map(f64::to_bits),
        );
        {
            let mut boxes = self.boxes.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(&(clear, asked)) = boxes.exclusions.get(&key)
                && (asked || !own)
            {
                boxes.hits += 1;
                return clear;
            }
            boxes.misses += 1;
        }
        // The stock is immutable for the lifetime of the cache. Concurrent
        // candidates may compute the same answer, and independent queries
        // can run without holding the cache lock over a native grid walk.
        let clear = box_is_clear(stock, bounds);
        let mut boxes = self.boxes.lock().unwrap_or_else(|error| error.into_inner());
        if boxes.exclusions.len() < MAX_CACHED_BOXES || boxes.exclusions.contains_key(&key) {
            boxes.exclusions.entry(key).or_insert((clear, own)).1 |= own;
        }
        clear
    }

    /// Certify a swept assembly using the same checks as [swept_stock_clear].
    pub fn swept_clear(
        &self,
        path: &dyn PoseCurve,
        assembly: &Assembly,
        cutting: bool,
        margin: f64,
    ) -> bool {
        let tool = assembly.profile();
        let kind = Kind::Clear {
            tool,
            cutting,
            margin,
        };
        self.ask(path, kind).clear()
    }

    /// Check for stock above a cut using the same sweep as [swept_stock_above].
    pub fn swept_above(&self, path: &dyn PoseCurve, height: f64, radius: f64) -> StockAbove {
        self.ask(path, Kind::Above { height, radius }).above()
    }

    fn ask<'b>(&'b self, path: &'b dyn PoseCurve, kind: Kind<&'b Profile>) -> SweptAnswer {
        let query = SweptQuery {
            scope: Some(self),
            ..SweptQuery::new(path, kind)
        };
        self.stock
            .swept(&query)
            .unwrap_or_else(|| query.answer(self.stock, Reader::Direct))
    }

    /// Return cache hit, miss and uncached query counts for profiling.
    pub fn stats(&self) -> LocalClearanceStats {
        let boxes = self.boxes.lock().unwrap_or_else(|error| error.into_inner());
        LocalClearanceStats {
            cache_hits: boxes.hits,
            cache_misses: boxes.misses,
            outside_scope: self.outside_scope.load(Ordering::Relaxed),
        }
    }
}

/// Check a swept assembly against a local stock snapshot, without meshing it.
/// A dexel answer covers the ray representation. Use [crate::motion::StockMotion]
/// before accepting motion through a region with unknown support between rays.
///
/// With `cutting` enabled only non-cutting bands require clearance. Each
/// swept interval is bounded by the pose at its midpoint plus the supplied
/// material-point travel bound. Unresolved boxes cannot certify a motion.
pub fn swept_stock_clear(
    stock: &dyn StockView,
    path: &dyn PoseCurve,
    assembly: &Assembly,
    cutting: bool,
    margin: f64,
) -> bool {
    let tool = assembly.profile();
    let kind = Kind::Clear {
        tool,
        cutting,
        margin,
    };
    SweptQuery::new(path, kind).ask_same_snapshot(stock).clear()
}

/// [swept_stock_clear] read from the box certificates of `stock` alone.
pub(super) fn swept_boxes_clear(
    stock: &dyn StockView,
    path: &dyn PoseCurve,
    tool: &Profile,
    cutting: bool,
    margin: f64,
) -> bool {
    let kind = Kind::Clear {
        tool,
        cutting,
        margin,
    };
    SweptQuery::new(path, kind)
        .answer(stock, Reader::Direct)
        .clear()
}

fn swept_clear(
    stock: &dyn StockView,
    bounds: Aabb3,
    path: &dyn PoseCurve,
    tool: &Profile,
    cutting: bool,
    margin: f64,
    excludes: impl Fn(Aabb3) -> bool,
) -> bool {
    let tips = path.fixed_axis_bounds().map(|(bounds, _)| bounds);
    let Some(mut sweep) = Sweep::new(stock, bounds, path, tips, margin, excludes) else {
        return false;
    };
    let bands = tool.bounding_cylinders();
    let reach = bands
        .iter()
        .map(|band| band.r_max.hypot(band.z_low.abs().max(band.z_high.abs())))
        .fold(0.0, f64::max);
    if path
        .covered_radius()
        .is_some_and(|radius| radius < reach || !radius.is_finite())
    {
        return false;
    }
    let bands = bands
        .iter()
        .zip(tool.segments())
        .filter(|(band, _)| !cutting || band.role != SegmentRole::Cutting)
        .map(|(&band, &segment)| (band, Some(segment)));
    matches!(
        sweep.interval(0.0, 1.0, bands, &|z| tool.radius_at(z)),
        Cell::Clear
    )
}

/// Where a swept check reads the stock from. The caller chooses one; the
/// check does not go on to another when its source cannot prove the sweep.
#[derive(Clone, Copy)]
pub enum SweptSource<'a> {
    /// Box certificates, with this cache of them in front.
    Scoped(&'a LocalStockClearance<'a>),
    /// Box certificates asked of the stock itself ([swept_stock_clear]).
    View(&'a dyn StockView),
    /// The stock's boundary mesh, swept by the contact checker.
    Scenes(&'a StockScenes<'a>),
}

/// The answer of [swept_stock_status].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SweptStatus {
    /// The swept assembly was proved clear of the stock. False covers both
    /// a sweep that meets stock and one that could not be proved.
    pub clear: bool,
    /// Pose samples charged to a mesh sweep's budget. `None` for box certificates.
    pub evaluations: Option<usize>,
}

/// Whether a swept assembly stays clear of stock, from one source. Every
/// band is widened by `options.required_margin`, and with `cutting` only the
/// non-cutting bands have to clear. The other options steer a mesh sweep
/// only, which is also the only source that can fail. On dexel stock the
/// result describes this representation and can omit unsampled material.
/// For motion approval use [crate::motion::StockMotion].
pub fn swept_stock_status(
    source: SweptSource<'_>,
    path: &dyn PoseCurve,
    assembly: &Assembly,
    cutting: bool,
    options: SweepOptions,
) -> std::result::Result<SweptStatus, ContactError> {
    swept_stock_status_until(source, path, assembly, cutting, options, None)
}

/// Like [swept_stock_status], allowing a mesh sweep to stop during a
/// nearest boundary query. Box proofs do not poll the flag.
pub fn swept_stock_status_until(
    source: SweptSource<'_>,
    path: &dyn PoseCurve,
    assembly: &Assembly,
    cutting: bool,
    options: SweepOptions,
    canceled: Option<&std::sync::atomic::AtomicBool>,
) -> std::result::Result<SweptStatus, ContactError> {
    let margin = options.required_margin;
    let boxes = |clear| SweptStatus {
        clear,
        evaluations: None,
    };
    Ok(match source {
        SweptSource::Scoped(stock) => boxes(stock.swept_clear(path, assembly, cutting, margin)),
        SweptSource::View(stock) => {
            boxes(swept_stock_clear(stock, path, assembly, cutting, margin))
        }
        SweptSource::Scenes(stock) => {
            let scene = if cutting {
                &stock.cuttable
            } else {
                &stock.solid
            };
            let result = swept_clearance_status_until(scene, assembly, path, options, canceled)?;
            SweptStatus {
                clear: matches!(result.status, SweepStatus::Clear),
                evaluations: Some(result.evaluations),
            }
        }
    })
}

/// A sweep through the stock above a cut, with a witness when stock was found.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum StockAbove {
    /// The swept cylinder was certified clear.
    Clear {
        /// Maximum possible height of the stock enclosure above any tip on the span.
        top_bound_mm: f64,
    },
    /// A tool pose and a point inside both the cylinder and stock.
    Occupied { tip: ToolPose, point: Point3 },
    /// Available bounds or subdivision could not certify a clear sweep.
    Unresolved,
}

/// Check a cylinder of the given radius from `height` above the programmed
/// tool tip to the top of the incoming stock enclosure. The path must have a
/// constant tool axis. Failure to prove exclusion is reported separately
/// from a point observed in stock.
pub fn swept_stock_above(
    stock: &dyn StockView,
    path: &dyn PoseCurve,
    height: f64,
    radius: f64,
) -> StockAbove {
    SweptQuery::new(path, Kind::Above { height, radius })
        .ask_same_snapshot(stock)
        .above()
}

fn swept_above(
    stock: &dyn StockView,
    bounds: Aabb3,
    path: &dyn PoseCurve,
    height: f64,
    radius: f64,
    excludes: impl Fn(Aabb3) -> bool,
) -> StockAbove {
    let Some((tips, axis)) = path.fixed_axis_bounds() else {
        return StockAbove::Unresolved;
    };
    let Some(sweep) = Sweep::new(stock, bounds, path, Some(tips), 0.0, excludes) else {
        return StockAbove::Unresolved;
    };
    let up = axis.get();
    let top = (bounds.max - tips.min).dot(up.max(Vec3::ZERO))
        + (bounds.min - tips.max).dot(up.min(Vec3::ZERO));
    if !top.is_finite() || !height.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return StockAbove::Unresolved;
    }
    if top <= height {
        return StockAbove::Clear { top_bound_mm: top };
    }
    let band = cutting_cylinder(height, top, radius);
    match band_sweep(sweep, band, axis.get()) {
        Cell::Clear => StockAbove::Clear { top_bound_mm: top },
        Cell::Occupied { tip, point } => StockAbove::Occupied { tip, point },
        // An inconclusive subdivision can still have a direct material
        // witness, including along an inclined move with a cardinal tool.
        // Keep the existing witness policy here. A finishing caller can
        // retry an unresolved sweep at its permitted inset radius.
        Cell::Unresolved => match sampled_stock_above(stock, path, height, top, radius) {
            Some((tip, point)) => StockAbove::Occupied { tip, point },
            None => StockAbove::Unresolved,
        },
    }
}

fn cutting_cylinder(z_low: f64, z_high: f64, r_max: f64) -> BoundingCylinder {
    BoundingCylinder {
        z_low,
        z_high,
        r_max,
        role: SegmentRole::Cutting,
    }
}

/// Whole-volume certificates and the existing cell witness, for either a
/// finite cutter band or a band ending at the stock enclosure.
fn band_sweep(
    mut sweep: Sweep<'_, impl Fn(Aabb3) -> bool>,
    band: BoundingCylinder,
    axis: Vec3,
) -> Cell {
    let radius = band.r_max;
    sweep.planar = PlanarSweep::new(sweep.path);
    sweep.check_cutting_history = true;
    let mut result = sweep.interval(0.0, 1.0, std::iter::once((band, None)), &|_| Some(radius));
    if matches!(result, Cell::Unresolved)
        && matches!(sweep.planar, Some(PlanarSweep::Arc { .. }))
        && is_cardinal(axis)
    {
        // Beside a curved wall, longest-side splitting can repeat the same
        // cross-section in many axial slices. Give the same proof a bounded
        // retry that tests whole columns before splitting their height.
        sweep.remaining = MAX_BOXES;
        sweep.column_axis = Some(axis.abs().max_position());
        result = sweep.interval(0.0, 1.0, std::iter::once((band, None)), &|_| Some(radius));
    }
    // This certificate extends up to the stock enclosure. It can also
    // certify a shorter finite band, without changing the positive search.
    if matches!(result, Cell::Unresolved)
        && columns::cleared(
            sweep.stock,
            sweep.bounds,
            sweep.path,
            axis,
            band.z_low,
            radius,
        )
    {
        return Cell::Clear;
    }
    result
}

fn is_cardinal(axis: Vec3) -> bool {
    [Vec3::X, Vec3::Y, Vec3::Z].contains(&axis.abs())
}

/// Look for stock just above `height` at evenly spaced poses, when the sweep
/// ran out of budget or cell size before settling it. Samples can only find
/// stock: finding none proves nothing.
fn sampled_stock_above(
    stock: &dyn StockView,
    path: &dyn PoseCurve,
    height: f64,
    top: f64,
    radius: f64,
) -> Option<(ToolPose, Point3)> {
    let travel = path.displacement_bound(0.0, 1.0);
    if !travel.is_finite() || travel < 0.0 {
        return None;
    }
    // About half a radius between poses, so neighbouring disks overlap.
    let steps = (travel / (0.5 * radius))
        .ceil()
        .clamp(1.0, MAX_ABOVE_INTERVALS as f64) as usize;
    (0..=steps).find_map(|step| {
        let tip = path.pose(step as f64 / steps as f64);
        let axis = tip.axis.get();
        let (u, v) = tip.axis.any_orthonormal_pair();
        let pad =
            128.0 * f64::EPSILON * (1.0 + tip.tip.abs().max_element() + height.abs() + radius);
        let base = tip.tip + axis * (height + pad);
        let (u, v) = (u.get(), v.get());
        let d = std::f64::consts::FRAC_1_SQRT_2;
        let directions = [
            u,
            (u + v) * d,
            v,
            (v - u) * d,
            -u,
            -(u + v) * d,
            -v,
            (u - v) * d,
        ];
        let spokes = directions
            .into_iter()
            .flat_map(|spoke| [0.5, 0.999].map(|scale| base + spoke * (scale * radius)));
        std::iter::once(base).chain(spokes).find_map(|point| {
            let local = point - tip.tip;
            let z = local.dot(axis);
            let inside = point.is_finite()
                && z >= height
                && z <= top
                && (local - axis * z).length() <= radius
                && stock.occupied(point).is_ok_and(|sample| sample.inside)
                && !stock.proves_clear(
                    &Region::CutHistoryBox(Aabb3 {
                        min: point,
                        max: point,
                    }),
                    0.0,
                );
            inside.then_some((tip, point))
        })
    })
}

#[derive(Clone, Copy)]
enum PlanarSweep {
    Line {
        from: Point3,
        to: Point3,
    },
    /// A level line on a non-Cartesian fixed axis.
    TiltedLine {
        from: Point3,
        to: Point3,
    },
    /// A level arc about the tool axis, on any fixed axis.
    Arc {
        center: Point3,
        /// Orthonormal directions across the tool axis.
        plane: [Vec3; 2],
        /// Axial range of the tips.
        level: [f64; 2],
        nominal: Seg2,
        correction: f64,
    },
}

impl PlanarSweep {
    fn new(path: &dyn PoseCurve) -> Option<Self> {
        let (curve, axis) = path.fixed_curve()?;
        // Refine the entire swept volume directly when there is a tight
        // radial bound. This avoids overlapping pose subdivisions near
        // material that is tangent to an entire finishing contour.
        match curve {
            Curve3::Arc { .. } => Self::arc(curve, axis),
            Curve3::Line { from, to } if !is_cardinal(axis.get()) => {
                Self::tilted_line(from, to, axis.get())
            }
            Curve3::Line { from, to } => {
                let axial = axis.get().abs().max_position();
                let axes = [(axial + 1) % 3, (axial + 2) % 3];
                (from != to
                    && from[axial] == to[axial]
                    && axes.iter().any(|&index| from[index] == to[index]))
                .then_some(Self::Line { from, to })
            }
            Curve3::Helix { .. } => None,
        }
    }

    /// An arc turning about the tool axis, admitted when level and coaxial
    /// within `LEVEL_TOLERANCE`. Its tips project across the axis onto a planar
    /// arc; on a Cartesian axis the projection reads two coordinates
    /// exactly. Cells test the arc's whole axial range.
    fn arc(curve: Curve3, axis: Unit3) -> Option<Self> {
        let Curve3::Arc {
            from,
            to,
            center,
            normal,
        } = curve
        else {
            return None;
        };
        let a = axis.get();
        let normal = normal.get().normalize();
        let tilt = normal.cross(a).length();
        if tilt.is_nan() || tilt > LEVEL_TOLERANCE {
            return None;
        }
        // Curve3 places each tip within |from − centre| of the centre plus
        // its endpoint correction, under |r0 − r1| + |Δh| ≤ 3·reach: within
        // 4·reach. Its construction turns with its points, so turning the
        // arc about its centre onto the axis, by ε with sin ε = `tilt`,
        // moves each tip by d ≤ 4·reach·ε. The turned arc is coaxial. Its
        // ends move by d, so the nominal built here from the unturned ends
        // lies within 2d of its nominal and its correction within 2d of
        // ours: each tip lies within the correction plus 5d across the
        // axis, and within 2d of the ends' axial range. ε ≤ 1.001·tilt at
        // `LEVEL_TOLERANCE`, so 24·reach·tilt covers both.
        let reach = (from - center).length().max((to - center).length());
        let slack = 24.0 * reach * tilt;
        let plane = if is_cardinal(a) {
            let axial = a.abs().max_position();
            [(axial + 1) % 3, (axial + 2) % 3].map(|index| [Vec3::X, Vec3::Y, Vec3::Z][index])
        } else {
            let (u, v) = axis.any_orthonormal_pair();
            [u.get(), v.get()]
        };
        let (s0, s1) = (from.dot(a), to.dot(a));
        let rise = (s1 - s0).abs();
        let length = curve.length();
        if rise.is_nan() || length.is_nan() || rise > LEVEL_TOLERANCE * length {
            return None;
        }
        let start = Self::project(from - center, plane);
        let end = Self::project(to - center, plane);
        let r0 = start.length();
        let r1 = end.length();
        let sweep = curve.sweep()?;
        if [r0, r1, sweep]
            .into_iter()
            .any(|value| !value.is_finite() || value <= 0.0)
        {
            return None;
        }
        let radius = r0.min(r1);
        let full = sweep == std::f64::consts::TAU;
        let from_2d = start * (radius / r0);
        let nominal = Seg2::Arc {
            center: Point2::ZERO,
            from: from_2d,
            to: if full { from_2d } else { end * (radius / r1) },
            ccw: normal.dot(plane[0].cross(plane[1])) > 0.0,
        };
        let angle_error = (nominal.sweep().abs() - sweep).abs();
        if angle_error > 128.0 * f64::EPSILON {
            return None;
        }
        // Curve3 translates the nominal arc by endpoint corrections.
        // The planar translation is an interpolation of the radius
        // adjustments at the two ends. A roundoff-closed circle can
        // additionally carry the stored end-to-start displacement.
        let roundoff = 128.0 * f64::EPSILON * (1.0 + radius + center.abs().max_element());
        let correction = (r0 - r1).abs()
            + radius * angle_error
            + roundoff
            + slack
            + if full { (start - end).length() } else { 0.0 };
        Some(Self::Arc {
            center,
            plane,
            level: [s0.min(s1) - slack, s0.max(s1) + slack],
            nominal,
            correction,
        })
    }

    fn project(p: Point3, [u, v]: [Vec3; 2]) -> Point2 {
        Point2::new(p.dot(u), p.dot(v))
    }

    /// The largest distance between the projections of a box's centre and
    /// its corners: the box's reach across the axis.
    fn projected_half(extent: Vec3, plane: [Vec3; 2]) -> f64 {
        [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)]
            .into_iter()
            .map(|(y, z)| {
                Self::project(Vec3::new(extent.x, y * extent.y, z * extent.z), plane).length()
            })
            .fold(0.0, f64::max)
            * 0.5
    }

    /// Whether `cell` lies wholly below or above the band of every tip whose
    /// axial coordinate is in `level`. `scale` bounds the coordinates read.
    fn beyond_band(cell: Aabb3, probe: &Probe, [low, high]: [f64; 2], scale: f64) -> bool {
        let axis = probe.pose.axis.get();
        let reach = probe.margin + 128.0 * f64::EPSILON * (1.0 + scale + probe.band.r_max);
        let (z, z_half) = (
            cell.center().dot(axis),
            (cell.extent() * 0.5).dot(axis.abs()),
        );
        z + z_half - low < probe.band.z_low - reach || z - z_half - high > probe.band.z_high + reach
    }

    /// A line on a tilted fixed axis, admitted when level within
    /// `LEVEL_TOLERANCE` and its run across the axis is nondegenerate. Cells
    /// test the whole axial range of the segment, so the tolerance only
    /// admits.
    fn tilted_line(from: Point3, to: Point3, axis: Vec3) -> Option<Self> {
        let segment = to - from;
        let length = segment.length();
        let run = (segment - axis * segment.dot(axis)).length_squared();
        let level = segment.dot(axis).abs() <= LEVEL_TOLERANCE * length;
        (length.is_finite() && run.is_finite() && run >= f64::MIN_POSITIVE && level)
            .then_some(Self::TiltedLine { from, to })
    }

    /// The pose on a tilted line nearest `cell` across the axis, or `None`
    /// when the cell lies beyond the band's axial range or radius from the
    /// whole segment.
    fn tilted_line_witness(
        from: Point3,
        to: Point3,
        cell: Aabb3,
        probe: &Probe,
    ) -> Option<ToolPose> {
        let axis = probe.pose.axis.get();
        let center = cell.center();
        let half = cell.extent() * 0.5;
        let scale = center.abs().max(from.abs()).max(to.abs()).max_element();
        let reach = probe.margin + 128.0 * f64::EPSILON * (1.0 + scale + probe.band.r_max);
        // Axial interval of the cell against the whole segment's.
        let (s0, s1) = (from.dot(axis), to.dot(axis));
        if Self::beyond_band(cell, probe, [s0.min(s1), s0.max(s1)], scale) {
            return None;
        }
        // Radial distance to the segment projected along the axis. The
        // projection is 1-Lipschitz, so half the diagonal covers the cell.
        let flat = |v: Vec3| v - axis * v.dot(axis);
        let (offset, run) = (flat(center - from), flat(to - from));
        let t = (offset.dot(run) / run.length_squared()).clamp(0.0, 1.0);
        if (offset - run * t).length() > probe.band.r_max + half.length() + reach {
            return None;
        }
        Some(ToolPose {
            tip: from.lerp(to, t),
            axis: probe.pose.axis,
        })
    }
}

struct Sweep<'a, F> {
    stock: &'a dyn StockView,
    bounds: Aabb3,
    excludes: F,
    path: &'a dyn PoseCurve,
    tip_bounds: Option<Aabb3>,
    planar: Option<PlanarSweep>,
    column_axis: Option<usize>,
    check_cutting_history: bool,
    margin: f64,
    remaining: usize,
}

impl<'a, F: Fn(Aabb3) -> bool> Sweep<'a, F> {
    fn new(
        stock: &'a dyn StockView,
        bounds: Aabb3,
        path: &'a dyn PoseCurve,
        tip_bounds: Option<Aabb3>,
        margin: f64,
        excludes: F,
    ) -> Option<Self> {
        if !margin.is_finite()
            || margin < 0.0
            || !bounds.min.is_finite()
            || !bounds.max.is_finite()
            || !bounds.min.cmplt(bounds.max).all()
        {
            return None;
        }
        Some(Self {
            stock,
            bounds,
            excludes,
            path,
            tip_bounds,
            planar: None,
            column_axis: None,
            check_cutting_history: false,
            margin,
            remaining: MAX_BOXES,
        })
    }

    fn interval(
        &mut self,
        start: f64,
        end: f64,
        bands: impl Iterator<Item = (BoundingCylinder, Option<ProfileSegment>)> + Clone,
        radius_at: &impl Fn(f64) -> Option<f64>,
    ) -> Cell {
        let mid = start.midpoint(end);
        let first = self.path.displacement_bound(start, mid);
        let last = self.path.displacement_bound(mid, end);
        let pose = self.path.pose(mid);
        if [first, last].into_iter().any(|d| !d.is_finite() || d < 0.0) || !pose.tip.is_finite() {
            return Cell::Unresolved;
        }
        let travel = first.max(last);
        let axis = pose.axis.get();
        // Length of each Cartesian unit vector projected into the cutter's
        // radial plane. The cross product avoids cancellation near an axis.
        let transverse = Vec3::new(
            axis.y.hypot(axis.z),
            axis.x.hypot(axis.z),
            axis.x.hypot(axis.y),
        );
        let mut clear = true;
        for (band, segment) in bands.clone() {
            let first = pose.tip + axis * band.z_low;
            let last = pose.tip + axis * band.z_high;
            let radial = transverse * band.r_max;
            let pad = 128.0
                * f64::EPSILON
                * (1.0 + first.abs().max(last.abs()).max_element() + band.r_max);
            let (min_shift, max_shift, motion) = match self.tip_bounds {
                Some(tips) => (
                    (tips.min - pose.tip).max(Vec3::splat(-travel)),
                    (tips.max - pose.tip).min(Vec3::splat(travel)),
                    0.0,
                ),
                None => (Vec3::ZERO, Vec3::ZERO, travel),
            };
            let margin = self.margin + motion + pad;
            let extent = radial + Vec3::splat(margin);
            let cell = Aabb3 {
                min: self.bounds.min.max(first.min(last) + min_shift - extent),
                max: self.bounds.max.min(first.max(last) + max_shift + extent),
            };
            let probe = Probe {
                pose,
                band,
                segment,
                margin,
                min_shift,
                max_shift,
            };
            let refine = self.planar.is_some() || travel <= MOTION_CELL;
            match self.cell(cell, &probe, radius_at, refine) {
                Cell::Clear => {}
                hit @ Cell::Occupied { .. } => return hit,
                Cell::Unresolved => clear = false,
            }
        }
        if clear {
            Cell::Clear
        } else if self.planar.is_none()
            && self.remaining > 0
            && travel > MIN_CELL
            && start < mid
            && mid < end
        {
            match self.interval(start, mid, bands.clone(), radius_at) {
                Cell::Clear => self.interval(mid, end, bands, radius_at),
                result => result,
            }
        } else {
            Cell::Unresolved
        }
    }

    fn cell(
        &mut self,
        cell: Aabb3,
        probe: &Probe,
        radius_at: &impl Fn(f64) -> Option<f64>,
        refine: bool,
    ) -> Cell {
        if cell.min.cmpge(cell.max).any() {
            return Cell::Clear;
        }
        if self.remaining == 0 {
            return Cell::Unresolved;
        }
        self.remaining -= 1;

        let pad = 64.0 * f64::EPSILON * (1.0 + cell.min.abs().max(cell.max.abs()).max_element());
        let closed = cell.expanded(pad);
        if probe.disjoint(cell)
            || (self.excludes)(closed)
            || self.check_cutting_history
                && self.stock.proves_clear(&Region::CutHistoryBox(closed), 0.0)
        {
            return Cell::Clear;
        }
        let center = cell.center();
        let witness = match self.planar {
            Some(PlanarSweep::Line { from, to }) => {
                let segment = to - from;
                let t = ((center - from).dot(segment) / segment.length_squared()).clamp(0.0, 1.0);
                ToolPose {
                    tip: from.lerp(to, t),
                    axis: probe.pose.axis,
                }
            }
            Some(PlanarSweep::TiltedLine { from, to }) => {
                match PlanarSweep::tilted_line_witness(from, to, cell, probe) {
                    Some(witness) => witness,
                    None => return Cell::Clear,
                }
            }
            Some(PlanarSweep::Arc {
                center: origin,
                plane,
                level,
                nominal,
                correction,
            }) => {
                let scale = center.abs().max(origin.abs()).max_element() + nominal.from().length();
                if PlanarSweep::beyond_band(cell, probe, level, scale) {
                    return Cell::Clear;
                }
                let point = PlanarSweep::project(center - origin, plane);
                let closest = nominal.closest_point(point);
                let half = PlanarSweep::projected_half(cell.extent(), plane);
                // Radial distance to the trace is 1-Lipschitz in the plane.
                if point.distance(closest) > probe.band.r_max + half + correction + probe.margin {
                    return Cell::Clear;
                }
                let start = nominal.from();
                let sweep = nominal.sweep();
                let angle = (sweep.signum() * start.perp_dot(closest))
                    .atan2(start.dot(closest))
                    .rem_euclid(std::f64::consts::TAU);
                // Past the end, take the nearer end: a point just before
                // the start wraps to nearly a full turn.
                let fraction = if angle <= sweep.abs() {
                    angle / sweep.abs()
                } else if angle - sweep.abs() < std::f64::consts::TAU - angle {
                    1.0
                } else {
                    0.0
                };
                self.path.pose(fraction)
            }
            None => probe.pose,
        };
        let local = center - witness.tip;
        let z = local.dot(probe.pose.axis.get());
        let radial = (local - probe.pose.axis.get() * z).length();
        if z >= probe.band.z_low
            && z <= probe.band.z_high
            && radius_at(z).is_some_and(|r| radial <= r)
            && self.stock.occupied(center).is_ok_and(|point| point.inside)
            && (!self.check_cutting_history
                || !self.stock.proves_clear(
                    &Region::CutHistoryBox(Aabb3 {
                        min: center,
                        max: center,
                    }),
                    0.0,
                ))
        {
            return Cell::Occupied {
                tip: witness,
                point: center,
            };
        }

        let extent = cell.extent();
        // Finishing can run between nearly coincident cutter sweeps. A
        // smaller box can certify coverage across their overlap without
        // changing the sweep budget or the programmed stock limits.
        let min_cell = if self.check_cutting_history {
            MIN_FINISH_CELL
        } else {
            MIN_CELL
        };
        let mut axis = extent.max_position();
        if let Some(column_axis) = self.column_axis {
            let mut transverse = extent;
            transverse[column_axis] = 0.0;
            if transverse.max_element() > min_cell {
                axis = transverse.max_position();
            }
        }
        if !refine || extent[axis] <= min_cell {
            return Cell::Unresolved;
        }
        let mut lower = cell;
        let mut upper = cell;
        lower.max[axis] = center[axis];
        upper.min[axis] = center[axis];
        match self.cell(lower, probe, radius_at, true) {
            Cell::Clear => self.cell(upper, probe, radius_at, true),
            result => result,
        }
    }
}

enum Cell {
    Clear,
    Occupied { tip: ToolPose, point: Point3 },
    Unresolved,
}

struct Probe {
    pose: ToolPose,
    band: BoundingCylinder,
    segment: Option<ProfileSegment>,
    margin: f64,
    min_shift: Vec3,
    max_shift: Vec3,
}

impl Probe {
    fn disjoint(&self, cell: Aabb3) -> bool {
        let axis = self.pose.axis.get();
        let local = Aabb3 {
            min: cell.min - self.pose.tip - self.max_shift,
            max: cell.max - self.pose.tip - self.min_shift,
        };
        let half = local.extent() * 0.5;
        let local = local.center();
        let z = local.dot(axis);
        let z_reach = half.dot(axis.abs()) + self.margin;
        let low = (z - z_reach).max(self.band.z_low);
        let high = (z + z_reach).min(self.band.z_high);
        if low > high {
            return true;
        }
        let radius = match self.segment {
            Some(ProfileSegment::Line { start, end, .. }) if end.z > start.z => {
                let radius_at = |z| {
                    let t = (z - start.z) / (end.z - start.z);
                    start.r + (end.r - start.r) * t
                };
                radius_at(low).max(radius_at(high))
            }
            _ => self.band.r_max,
        };
        let radial = if [Vec3::X, Vec3::Y, Vec3::Z].contains(&axis.abs()) {
            // Closest point in the Cartesian projection of the cell.
            let gap = (local.abs() - half).max(Vec3::ZERO);
            (gap * (Vec3::ONE - axis.abs())).length()
        } else {
            // The radial norm changes by at most the Cartesian travel.
            (local - axis * z).length() - half.length()
        };
        radial > radius + self.margin
    }
}

#[test]
fn swept_delegated_reads_do_not_hide_direct_reads_at_the_same_address() {
    let bounds = Aabb3 {
        min: Point3::ZERO,
        max: Point3::splat(1.0),
    };
    let stock = crate::AnalyticStock::new(crate::StockBlank::Box(bounds), 0.01).unwrap();
    let cache = LocalStockClearance::new(&stock, bounds).unwrap();
    assert!(!cache.cached_box(&stock, bounds, Reader::Delegated));
    assert!(!cache.excludes_box(bounds));
    assert_eq!(cache.stats().cache_misses, 2);
    assert!(!cache.excludes_box(bounds));
    assert_eq!(cache.stats().cache_hits, 1);
}
