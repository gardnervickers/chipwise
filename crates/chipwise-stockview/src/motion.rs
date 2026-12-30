//! Stock approval on the continuous part-frame model. The sampled view is
//! useful for finding candidates, never as a substitute for this check.
use crate::{
    Assembly, Pose, StockView,
    proof::{Budget, Clearance, Policy, Prefix, Profile, Reason, Stop, Stroke},
};
use chipwise_dexel::tool::RevolvedTool;
use chipwise_geom::{Point3, Unit3, array};

mod angular;
mod read_log;
use read_log::{Branch, Limit, Question};
pub use read_log::{FrozenMotionLog, MotionBudget, MotionLog, MotionSource};

/// Complete original enclosure, for machine-body and setup clearance.
/// Missing material bounds in a sampled model have no bearing on this box.
pub fn enclosure(stock: &dyn StockView) -> Option<crate::StockBlank> {
    if let Some(blank) = stock.enclosing_blank() {
        return Some(blank);
    }
    let bounds = stock.motion_source().prefix?.bounds();
    Some(crate::StockBlank::Box(chipwise_geom::Aabb3 {
        min: Point3::from_array(bounds.min),
        max: Point3::from_array(bounds.max),
    }))
}

/// Outer distance source for a separate, non-cutting machine body. Unlike
/// an assembly sweep it never enters previously cut space without proof.
/// For carried rectangular stock try tightening each face independently
/// by proving the entire discarded slab empty, including its boundary.
/// A sampled extent only proposes the amount to discard.
pub fn machine_enclosure(stock: &dyn StockView) -> Option<crate::StockBlank> {
    let original = enclosure(stock)?;
    if !matches!(original, crate::StockBlank::Box(_)) {
        return Some(original);
    }
    let pad = stock.sampling_error();
    let Some(sample) = stock
        .material_bounds()
        .filter(|_| pad.is_finite() && pad >= 0.)
    else {
        return Some(original);
    };
    Some(
        tighten_enclosure(stock, sample.expanded(pad))
            .map(crate::StockBlank::Box)
            .unwrap_or(original),
    )
}

/// An outer box of all remaining stock. A proposed box may come from a
/// sample or a measurement. Only discard material outside the proposal
/// after covering the whole discarded slab with proved air. Keep the
/// original face on any inconclusive result.
pub fn tighten_enclosure(
    stock: &dyn StockView,
    sample: chipwise_geom::Aabb3,
) -> Option<chipwise_geom::Aabb3> {
    let source = stock.motion_source();
    let bounds = tighten(&source.prefix?, sample, &|| false);
    if let Some(log) = source.log {
        log.tighten(sample, bounds);
    }
    Some(chipwise_geom::Aabb3 {
        min: Point3::from_array(bounds.min),
        max: Point3::from_array(bounds.max),
    })
}

fn tighten(
    prefix: &Prefix,
    sample: chipwise_geom::Aabb3,
    canceled: &dyn Fn() -> bool,
) -> crate::proof::Bounds {
    use crate::proof::{Bounds, Class};

    fn empty<const SINGLE: bool>(
        prefix: &Prefix,
        slab: Bounds,
        depth: u8,
        budget: &mut Budget<'_>,
    ) -> bool {
        if SINGLE {
            match prefix.removed_by_one(slab, budget) {
                Ok(true) => return true,
                Ok(false) => {}
                Err(_) => return false,
            }
        } else {
            match prefix.classify(slab, budget) {
                Ok(Class::Air) => return true,
                Ok(Class::Unknown(_)) => {}
                _ => return false,
            }
        }
        if depth == 0 {
            return false;
        }
        let span = |i: usize| slab.max[i] - slab.min[i];
        let i = (0..3).max_by(|&a, &b| span(a).total_cmp(&span(b))).unwrap();
        let mid = slab.min[i].midpoint(slab.max[i]);
        if !(slab.min[i] < mid && mid < slab.max[i]) {
            return false;
        }
        let (mut low, mut high) = (slab, slab);
        low.max[i] = mid;
        high.min[i] = mid;
        empty::<SINGLE>(prefix, low, depth - 1, budget)
            && empty::<SINGLE>(prefix, high, depth - 1, budget)
    }

    let mut bounds = prefix.bounds();
    let mut budget = Budget::new(64_000, 64 * 1024, canceled);
    let mut clear = |slab| {
        // A faced slab often predates thousands of unrelated detail cuts.
        // Try covering each closed child by one eroded cutting layer. This
        // search allocates nothing. Leave most work to the general proof
        // for remounted, irregular or jointly covered material.
        let (work, bytes) = budget.remaining();
        let mut probe = Budget::new(work / 4, bytes, canceled);
        let proved = empty::<true>(prefix, slab, 18, &mut probe);
        budget.charge(probe.stats().work).is_ok()
            && (proved || empty::<false>(prefix, slab, 18, &mut budget))
    };
    for i in 0..3 {
        if sample.min[i] > bounds.min[i] && sample.min[i] < bounds.max[i] {
            let mut slab = bounds;
            slab.max[i] = sample.min[i];
            if clear(slab) {
                bounds.min[i] = sample.min[i];
            }
        }
        if sample.max[i] < bounds.max[i] && sample.max[i] > bounds.min[i] {
            let mut slab = bounds;
            slab.min[i] = sample.max[i];
            if clear(slab) {
                bounds.max[i] = sample.max[i];
            }
        }
    }
    bounds
}

/// One assembly on a private branch of the incoming history. Cloning the
/// branch permits speculative routing without advancing the accepted path.
#[derive(Clone)]
pub struct StockMotion {
    branch: Option<Branch>,
    prefix: Prefix,
    profile: Profile,
    // A private command sequence. Exact returns cannot match a previous
    // operation or enter an earlier compensation interval, even if two
    // assemblies have bit-identical nominal geometry.
    active: Profile,
    sequence: u64,
    possible_removal: bool,
}

impl StockMotion {
    /// A true enclosure, when supplied, can still prove an exterior path.
    /// It cannot prove a material witness in the actual blank.
    pub fn new(stock: &dyn StockView, assembly: &Assembly) -> Result<Self, Stop> {
        Self::from_source(stock, assembly, MotionSource::from_stock(stock))
    }

    /// Like [Self::new], allowing a planning decorator to replay just the
    /// decisions on another prefix. Use independent fresh budgets for single
    /// queries, or one serial sequence per branch. Clone the branch for each
    /// concurrent multi-query sequence. A serial sequence may continue its
    /// previous budget or replenish work while carrying retained bytes.
    /// Inspecting the prefix, using counters to choose a path, or sharing
    /// a budget with another branch requires [Self::new] instead.
    pub fn for_path(stock: &dyn StockView, assembly: &Assembly) -> Result<Self, Stop> {
        Self::from_source(stock, assembly, stock.motion_source())
    }

    fn from_source(
        stock: &dyn StockView,
        assembly: &Assembly,
        source: MotionSource,
    ) -> Result<Self, Stop> {
        let prefix = source
            .prefix
            .or_else(|| {
                let shape = crate::commit::shape(stock.enclosing_blank()?);
                chipwise_dexel::stock::seed::shape(shape)
                    .map(|bound| Prefix::new(std::sync::Arc::new(Outer(bound))))
            })
            .ok_or(Stop::Unknown(Reason::History))?;
        let profile = Profile::from_revolved(&RevolvedTool::from(assembly))?;
        let branch = source.log.and_then(|log| log.start(&profile));
        Ok(Self::start(prefix, profile, branch))
    }

    fn start(prefix: Prefix, profile: Profile, branch: Option<Branch>) -> Self {
        let active = profile.clone().with_domain([0; 32]);
        Self {
            branch,
            prefix,
            profile,
            active,
            sequence: 0,
            possible_removal: false,
        }
    }

    /// Continue with the same material history and another assembly.
    pub fn change_tool(&mut self, assembly: &Assembly) -> Result<(), Stop> {
        // Multi-tool lowering binds the entire ordered program.
        if let Some(branch) = &self.branch {
            branch.discard();
        }
        self.profile = Profile::from_revolved(&RevolvedTool::from(assembly))?;
        self.restart()
    }

    fn restart(&mut self) -> Result<(), Stop> {
        self.sequence = self.sequence.checked_add(1).ok_or(Stop::Invalid)?;
        let mut domain = [0; 32];
        domain[..8].copy_from_slice(&self.sequence.to_le_bytes());
        self.active = self.profile.clone().with_domain(domain);
        Ok(())
    }

    /// Enclosure of the original solid, even when no sampled stock remains.
    pub fn bounds(&self) -> crate::proof::Bounds {
        self.prefix.bounds()
    }

    fn stroke(&self, from: Pose, end: Point3, error: f64, cutting: bool) -> Stroke {
        Stroke {
            profile: self.profile.clone(),
            from: array::Pose {
                tip: from.tip.to_array(),
                axis: from.axis.get().to_array(),
            },
            end: end.to_array(),
            error,
            cutting,
        }
    }

    /// Whole-assembly straight travel. Includes both endpoints. No reversal
    /// credit is given to a station, a lateral move or a separately queried leg.
    pub fn travel(
        &self,
        from: Point3,
        to: Point3,
        axis: Unit3,
        gap: f64,
        budget: &mut Budget<'_>,
    ) -> Result<Clearance, Stop> {
        self.fixed(from, to, axis, false, gap, budget)
    }

    /// Require stock clearance for arbitrary tool rotations about this
    /// station. The caller includes assembly reach and desired separation
    /// in the radius. The box encloses the entire swept ball.
    pub fn park(&self, tip: Point3, radius: f64, budget: &mut Budget<'_>) -> bool {
        let limit = self.branch.as_ref().map(|_| Limit::begin(budget));
        let answer = self.park_inner(tip, radius, budget);
        if let (Some(branch), Some(limit)) = (&self.branch, limit) {
            branch.record(limit, budget, answer, |value| {
                Question::Park(tip, radius, value)
            });
        }
        answer.unwrap_or(false)
    }

    fn park_inner(&self, tip: Point3, radius: f64, budget: &mut Budget<'_>) -> Result<bool, Stop> {
        if !radius.is_finite() || radius < 0. || !tip.is_finite() {
            return Err(Stop::Invalid);
        }
        let region = crate::proof::Bounds {
            min: std::array::from_fn(|i| (tip[i] - radius).next_down()),
            max: std::array::from_fn(|i| (tip[i] + radius).next_up()),
        };
        Ok(self.prefix.classify(region, budget)? == crate::proof::Class::Air)
    }

    /// A speculative fixed-axis stroke, without history advancement.
    /// Only a cutting stroke may omit the cutter from the obstacle check.
    pub fn fixed(
        &self,
        from: Point3,
        to: Point3,
        axis: Unit3,
        cutting: bool,
        gap: f64,
        budget: &mut Budget<'_>,
    ) -> Result<Clearance, Stop> {
        let limit = self.branch.as_ref().map(|_| Limit::begin(budget));
        let answer = self
            .prefix
            .check(
                &self.stroke(Pose { tip: from, axis }, to, 0.0, cutting),
                Policy {
                    cutter_gap: gap,
                    body_gap: gap,
                    allow_retrace: false,
                },
                budget,
            )
            .map(|decision| self.qualify(decision));
        if let (Some(branch), Some(limit)) = (&self.branch, limit) {
            branch.record(limit, budget, answer, |value| {
                Question::Fixed(from, to, axis, cutting, gap, value)
            });
        }
        answer
    }

    fn qualify(&self, decision: Clearance) -> Clearance {
        if let Clearance::Contact { component, .. } = decision
            && self.possible_removal
        {
            // A compensated cut with unknown displacement may have removed
            // this point. Its absence is also unproved.
            return Clearance::Unknown {
                component,
                reason: Reason::History,
            };
        }
        decision
    }

    /// Try a non-cutting descent onto or feed across an exact previously cut floor.
    /// A success only establishes that the cutter enters no fresh interior.
    /// A descent must start in air and the body needs its full gap throughout.
    /// Call this only when zero-gap feed is authorized, never for a
    /// rapid, wear move or any move with independent motion uncertainty.
    pub fn covered_feed(
        &mut self,
        from: Point3,
        to: Point3,
        axis: Unit3,
        body_gap: f64,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let limit = self.branch.as_ref().map(|_| Limit::begin(budget));
        let answer = self.covered_feed_inner(from, to, axis, body_gap, budget);
        if let (Some(branch), Some(limit)) = (&self.branch, limit) {
            branch.record(limit, budget, answer, |value| {
                Question::Feed(from, to, axis, body_gap, value)
            });
        }
        answer
    }

    fn covered_feed_inner(
        &mut self,
        from: Point3,
        to: Point3,
        axis: Unit3,
        body_gap: f64,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let mut stroke = self.stroke(Pose { tip: from, axis }, to, 0., false);
        stroke.profile = self.active.clone();
        let policy = Policy {
            cutter_gap: 0.,
            body_gap,
            allow_retrace: true,
        };
        if self.prefix.landing(&stroke, policy, budget)?
            || self.prefix.level_feed(&stroke, policy, budget)?
        {
            self.prefix.push(stroke, budget)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Execute a validated fixed-axis rise, including the high join.
    /// Preserve the full deviation for subsequent stock queries.
    pub fn axial_rise(
        &mut self,
        from: Pose,
        to: Point3,
        rise: f64,
        policy: Policy,
        budget: &mut Budget<'_>,
    ) -> Result<Clearance, Stop> {
        let limit = self.branch.as_ref().map(|_| Limit::begin(budget));
        let mut stroke = self.stroke(from, to, 0., false);
        stroke.profile = self.active.clone();
        let answer = self
            .prefix
            .joined_lift(&stroke, rise, policy, budget)
            .and_then(|(answer, deviation)| {
                if matches!(answer, Clearance::Clear | Clearance::Retrace) {
                    stroke.error = deviation;
                    self.prefix.push(stroke, budget)?;
                }
                Ok(answer)
            });
        if let (Some(branch), Some(limit)) = (&self.branch, limit) {
            branch.record(limit, budget, answer, |value| {
                Question::Rise(from, to, rise, policy, value)
            });
        }
        answer
    }

    /// Try the actual rising chord of a fed withdrawal, with no new
    /// material engagement. Like [Self::covered_feed], this is only for a
    /// commanded straight, zero-gap feed with no compensation or other error.
    pub fn withdrawal(
        &mut self,
        from: Point3,
        to: Point3,
        axis: Unit3,
        body_gap: f64,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let limit = self.branch.as_ref().map(|_| Limit::begin(budget));
        let mut stroke = self.stroke(Pose { tip: from, axis }, to, 0., false);
        stroke.profile = self.active.clone();
        let policy = Policy {
            cutter_gap: 0.,
            body_gap,
            allow_retrace: false,
        };
        let answer = self
            .prefix
            .withdrawal(&stroke, policy, budget)
            .and_then(|covered| {
                if covered {
                    self.prefix.push(stroke, budget)?;
                }
                Ok(covered)
            });
        if let (Some(branch), Some(limit)) = (&self.branch, limit) {
            branch.record(limit, budget, answer, |value| {
                Question::Withdrawal(from, to, axis, body_gap, value)
            });
        }
        answer
    }

    /// Check against the prefix *before* the move. Publish removal only
    /// after a successful check, never after a refusal or an interrupted query.
    pub fn advance(
        &mut self,
        from: Pose,
        to: Pose,
        cutting: bool,
        credit_removal: bool,
        deviation: f64,
        policy: Policy,
        budget: &mut Budget<'_>,
    ) -> Result<Clearance, Stop> {
        let limit = self.branch.as_ref().map(|_| Limit::begin(budget));
        let answer =
            self.advance_inner(from, to, cutting, credit_removal, deviation, policy, budget);
        if let (Some(branch), Some(limit)) = (&self.branch, limit) {
            branch.record(limit, budget, answer, |value| {
                Question::Advance(from, to, cutting, credit_removal, deviation, policy, value)
            });
        }
        answer
    }

    fn advance_inner(
        &mut self,
        from: Pose,
        to: Pose,
        cutting: bool,
        credit_removal: bool,
        deviation: f64,
        mut policy: Policy,
        budget: &mut Budget<'_>,
    ) -> Result<Clearance, Stop> {
        policy.allow_retrace &= credit_removal;
        let mut stroke = self.stroke(from, to.tip, deviation, cutting);
        stroke.profile = self.active.clone();
        let mut decision = if from.axis != to.axis {
            let end_axis = to.axis.get().to_array();
            let result = angular::check(&self.prefix, &stroke, end_axis, policy, budget)?;
            stroke.profile = stroke.profile.with_turn(stroke.from.axis, end_axis)?;
            result
        } else {
            self.prefix.check(&stroke, policy, budget)?
        };
        if matches!(decision, Clearance::Unknown { .. })
            && cutting
            && credit_removal
            && from.axis == to.axis
            && from.tip != to.tip
        {
            // A following shank may enter material already cleared during
            // this long cut. Split time on a private branch. Never advance
            // that branch past an unapproved prefix.
            let used = budget.stats().bytes;
            let mut trial = self.prefix.clone();
            let result = split(&mut trial, &stroke, policy, 0, budget);
            drop(trial);
            budget.release(budget.stats().bytes - used);
            if result? {
                decision = Clearance::Clear;
            }
        }
        if matches!(decision, Clearance::Clear | Clearance::Retrace) {
            self.possible_removal |= cutting && !credit_removal;
            stroke.cutting &= credit_removal;
            if !credit_removal {
                self.restart()?;
            }
            self.prefix.push(stroke, budget)?;
        }
        Ok(self.qualify(decision))
    }
}

// Each child inherits its parent's displacement bound at corresponding
// parameters. Add the rounding of its midpoint before using it as removal.
fn split(
    prefix: &mut Prefix,
    stroke: &Stroke,
    policy: Policy,
    depth: u8,
    budget: &mut Budget<'_>,
) -> Result<bool, Stop> {
    if depth == 10 {
        return Ok(false);
    }
    let a = stroke.from.tip;
    let b = stroke.end;
    let mid = std::array::from_fn(|i| a[i].midpoint(b[i]));
    if mid == a || mid == b {
        return Ok(false);
    }
    let scale = a.into_iter().chain(b).map(f64::abs).fold(1., f64::max);
    let error = (stroke.error + scale * (16. * f64::EPSILON)).next_up();
    for (from, end) in [(a, mid), (mid, b)] {
        let mut part = stroke.clone();
        part.from.tip = from;
        part.end = end;
        part.error = error;
        match prefix.check(&part, policy, budget)? {
            Clearance::Clear => prefix.push(part, budget)?,
            Clearance::Unknown { .. } if split(prefix, &part, policy, depth + 1, budget)? => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

struct Outer(Prefix);

impl crate::proof::Seed for Outer {
    fn bounds(&self) -> crate::proof::Bounds {
        self.0.bounds()
    }

    fn classify(
        &self,
        region: crate::proof::Bounds,
        budget: &mut Budget<'_>,
    ) -> Result<crate::proof::Class, Stop> {
        use crate::proof::Class;
        Ok(match self.0.classify(region, budget)? {
            Class::Air => Class::Air,
            _ => Class::Unknown(Reason::History),
        })
    }
}

/// Stock may remain at most this far along the positive axis from the
/// requested bottom. Only `Empty` proves the entire column clear. The upper
/// bound is for choosing a safe approach, never a measured stock height.
#[derive(Clone, Copy, Debug)]
pub enum Column {
    Empty,
    Upper(f64),
}

/// Cover the full cylindrical footprint to the original stock top. The
/// fixed radius and tip interval specify the question independently of a
/// ray grid. Failed subdivisions only make the bound higher.
pub fn column(
    stock: &dyn StockView,
    bottom: Point3,
    axis: Unit3,
    radius: f64,
    precision: f64,
    budget: &mut Budget<'_>,
) -> Result<Column, Stop> {
    use chipwise_dexel::stock::planning::{ProfileSlab, SlabRadius};
    if !(radius.is_finite() && radius > 0.0 && precision.is_finite() && precision > 0.0)
        || !bottom.is_finite()
    {
        return Err(Stop::Invalid);
    }
    let prefix = stock
        .continuous_stock()
        .ok_or(Stop::Unknown(Reason::History))?;
    let b = prefix.bounds();
    let bounds = chipwise_geom::Aabb3 {
        min: Point3::from_array(b.min),
        max: Point3::from_array(b.max),
    };
    let scale = bounds
        .min
        .abs()
        .max(bounds.max.abs())
        .max(bottom.abs())
        .max_element();
    let pad = (scale + radius + 1.0) * (256.0 * f64::EPSILON);
    let height = (crate::StockBlank::Box(bounds).support_from(bottom, axis) + pad).next_up();
    if !height.is_finite() {
        return Err(Stop::Invalid);
    }
    budget.charge(1)?;
    if height < 0.0 {
        return Ok(Column::Empty);
    }
    let profile = Profile::from_slabs(
        &[ProfileSlab {
            z: [0.0, radius],
            radius: SlabRadius::Linear {
                low: radius,
                high: radius,
            },
            component: crate::Component::Cutter,
        }],
        0.0,
    )?;
    let clear = |z: f64, budget: &mut Budget<'_>| {
        let stroke = Stroke {
            profile: profile.clone(),
            from: array::Pose {
                tip: (bottom + axis.get() * z).to_array(),
                axis: axis.get().to_array(),
            },
            end: (bottom + axis.get() * height).to_array(),
            cutting: false,
            error: pad,
        };
        prefix.check(
            &stroke,
            Policy {
                cutter_gap: 0.0,
                body_gap: 0.0,
                allow_retrace: false,
            },
            budget,
        )
    };
    if clear(0.0, budget)? == Clearance::Clear {
        return Ok(Column::Empty);
    }
    let (mut lo, mut hi) = (0.0_f64, height);
    while hi - lo > precision {
        let mid = lo.midpoint(hi);
        if !(lo < mid && mid < hi) {
            break;
        }
        match clear(mid, budget) {
            Ok(Clearance::Clear) => hi = mid,
            Ok(_) => lo = mid,
            Err(Stop::Unknown(_)) => break,
            Err(stop) => return Err(stop),
        }
    }
    Ok(Column::Upper(hi))
}

impl StockMotion {
    /// Material-removal decision only. The same nominal stroke within a
    /// machining tolerance does not certify strict non-cutting clearance.
    pub fn already_cut(
        &self,
        from: Point3,
        to: Point3,
        axis: Unit3,
        tolerance: f64,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let limit = self.branch.as_ref().map(|_| Limit::begin(budget));
        let answer = self.prefix.previous_cut(
            &self.stroke(Pose { tip: from, axis }, to, 0.0, true),
            tolerance,
            budget,
        );
        if let (Some(branch), Some(limit)) = (&self.branch, limit) {
            branch.record(limit, budget, answer, |value| {
                Question::Repeat(from, to, axis, tolerance, value)
            });
        }
        answer
    }
}

#[test]
fn early_facing_can_tighten_a_transfer_but_a_web_or_uncertainty_keeps_the_blank() {
    use crate::proof::Bounds;
    use chipwise_cutter::CutterShape;
    use chipwise_dexel::{
        stock::{StockShape, seed},
        tool::Tool,
    };
    let blank = seed::shape(StockShape::Box {
        min: [-2.; 3],
        max: [2.; 3],
    })
    .unwrap();
    let mut budget = Budget::new(1_000_000, 8 << 20, &|| false);
    let tool = Tool::from_shape(1, CutterShape::Flat { diameter: 2.1 }, 3., 5., 2.1, &[]).unwrap();
    let profile = Profile::new(&tool).unwrap();
    let pass = |y, cutting, error| Stroke {
        profile: profile.clone(),
        from: array::Pose {
            tip: [-3., y, 0.],
            axis: [0., 0., 1.],
        },
        end: [3., y, 0.],
        cutting,
        error,
    };
    let mut left = blank.clone();
    left.push(pass(-1., true, 0.01), &mut budget).unwrap();
    let half = Bounds {
        min: [-2., -2., 0.25],
        max: [2., 0., 2.],
    };
    let sample = chipwise_geom::Aabb3 {
        min: Point3::splat(-2.),
        max: Point3::new(2., 2., 0.25),
    };
    let mut both = left.clone();
    both.push(pass(1., true, 0.01), &mut budget).unwrap();
    // Numerous overlapping later movements should not hide the two early cuts.
    for _ in 0..4096 {
        both.push(pass(0., false, 0.), &mut budget).unwrap();
    }
    let mut tiny = Budget::new(64, 1, &|| false);
    assert!(both.removed_by_one(half, &mut tiny).unwrap());
    assert_eq!(tiny.stats().peak_bytes, 0);
    assert!(
        !both
            .removed_by_one(
                Bounds {
                    max: [2.; 3],
                    ..half
                },
                &mut budget
            )
            .unwrap()
    );
    assert_eq!(tighten(&both, sample, &|| false).max[2], 0.25);
    assert_eq!(tighten(&both, sample, &|| true), blank.bounds());
    assert_eq!(
        both.removed_by_one(half, &mut Budget::new(1, 1, &|| false)),
        Err(Stop::Unknown(Reason::Work))
    );
    // Same proposed box. A narrow central web, a rapid instead of a cut,
    // and an error larger than the overlap each invalidate it.
    for second in [
        pass(1.12, true, 0.),
        pass(1., false, 0.),
        pass(1., true, 0.12),
    ] {
        let mut sibling = left.clone();
        sibling.push(second, &mut budget).unwrap();
        assert_eq!(tighten(&sibling, sample, &|| false), blank.bounds());
    }
    let mut failed = both;
    assert!(
        failed
            .push(pass(0., true, 0.), &mut Budget::new(0, 1, &|| false))
            .is_err()
    );
    assert!(failed.removed_by_one(half, &mut budget).is_err());
    assert_eq!(tighten(&failed, sample, &|| false), blank.bounds());
}
