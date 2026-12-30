//! Persistent broad phase. The prefix length is a binary counter. Every
//! set bit owns one balanced tree of that size. Carry joins two adjacent
//! time windows and computes their union box. Append is amortized constant
//! work, a fork copies only the small frontier on its next append. No
//! incomplete tree, tile sample or stale build can satisfy a query.

use super::*;
use sha2::{Digest, Sha256};

const ARC_HEADER: usize = 2 * size_of::<usize>();
const LEVELS: usize = u32::BITS as usize;

#[derive(Clone)]
struct Tree {
    bounds: Bounds,
    items: Items,
}

#[derive(Clone)]
enum Items {
    Leaf(Arc<Stroke>),
    Span(Arc<Span>),
    Turn(Arc<Turn>),
    Pair(Arc<[Tree; 2]>),
}

// A span can refer only to an ordinary full leaf, never another span,
// a forest or a prefix. The immutable owner already occurs in this tree.
struct Span {
    basis: Arc<Stroke>,
    tip: Point,
    end: Point,
    error: f64,
    cutting: bool,
}

impl Span {
    fn stroke(&self) -> Stroke {
        Stroke {
            from: Pose {
                tip: self.tip,
                axis: self.basis.from.axis,
            },
            end: self.end,
            error: self.error,
            cutting: self.cutting,
            profile: self.basis.profile.clone(),
        }
    }
}

// Variable motion shares only the immutable tool data. Preserve its
// exact bound, even on stationary endpoints interleaved with turns.
struct Turn {
    span: Span,
    orientation: Orientation,
}

#[derive(Clone, Copy)]
struct Orientation {
    axis: Point,
    angle: f64,
    ball_chord: Option<(Point, f64)>,
}

impl Orientation {
    fn of(s: &Stroke) -> Self {
        Self {
            axis: s.from.axis,
            angle: s.profile.angle,
            ball_chord: s.profile.ball_chord,
        }
    }

    fn agrees(self, other: Self) -> bool {
        let bits = |x: Self| {
            (
                x.axis.map(f64::to_bits),
                x.angle.to_bits(),
                x.ball_chord
                    .map(|(end, error)| (end.map(f64::to_bits), error.to_bits())),
            )
        };
        bits(self) == bits(other)
    }
}

impl Turn {
    fn stroke(&self) -> Stroke {
        let mut s = self.span.stroke();
        s.from.axis = self.orientation.axis;
        s.profile.angle = self.orientation.angle;
        s.profile.ball_chord = self.orientation.ball_chord;
        s
    }
}

#[derive(Clone)]
struct Forest {
    basis: Option<Arc<Stroke>>,
    last_turn: Option<Arc<Turn>>,
    len: u32,
    roots: Vec<Tree>,
}

#[derive(Clone)]
pub struct Prefix {
    pub(super) seed: Arc<dyn Seed>,
    forest: Option<Arc<Forest>>,
    digest: Option<[u8; 32]>,
    error: Option<f64>,
    failed: Option<Stop>,
}

impl fmt::Debug for Prefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Prefix")
            .field("bounds", &self.bounds())
            .field("strokes", &self.forest.as_ref().map_or(0, |t| t.len))
            .field("failed", &self.failed)
            .finish_non_exhaustive()
    }
}

impl Prefix {
    pub fn new(seed: Arc<dyn Seed>) -> Self {
        let failed = (!seed.bounds().valid()).then_some(Stop::Invalid);
        Self {
            digest: seed.fingerprint(),
            error: seed.uncertainty(),
            seed,
            forest: None,
            failed,
        }
    }

    pub fn is_complete(&self) -> bool {
        self.failed.is_none()
    }

    pub fn bounds(&self) -> Bounds {
        self.seed.bounds()
    }
    pub fn seed_depth(&self) -> usize {
        self.seed.depth()
    }

    /// This is a geometry dependency, not a publication token. Producers
    /// also bind their branch, program, cursor and request generation.
    pub fn fingerprint(&self) -> Option<[u8; 32]> {
        self.failed.is_none().then_some(self.digest).flatten()
    }

    pub fn uncertainty(&self) -> Option<f64> {
        self.failed.is_none().then_some(self.error).flatten()
    }

    /// Charge uniquely retained allocations. Returning false means the
    /// caller has already visited this immutable subtree.
    pub fn visit_shared_allocations(&self, visit: &mut dyn FnMut(usize, usize) -> bool) {
        let key = Arc::as_ptr(&self.seed) as *const () as usize;
        if visit(key, ARC_HEADER + size_of_val(self.seed.as_ref())) {
            self.seed.visit_shared_allocations(visit);
        }
        if let Some(forest) = &self.forest
            && visit(
                Arc::as_ptr(forest) as usize,
                ARC_HEADER + size_of::<Forest>() + forest.roots.capacity() * size_of::<Tree>(),
            )
        {
            for root in &forest.roots {
                root.visit(visit);
            }
        }
    }

    /// Append exactly one declared stroke. On any failure the receiver
    /// is unusable. Retry from a clone of the original or rebuild it.
    pub fn push(&mut self, stroke: Stroke, budget: &mut Budget<'_>) -> Result<(), Stop> {
        self.append(stroke, None, budget).map(|_| ())
    }

    pub(in crate::stock) fn include_uncertainty(&mut self, error: f64) {
        self.error = self.error.map(|old| old.max(error));
    }

    // Only the sealed measurement window may omit disjoint leaves. Do
    // the same validation and uncertainty accounting even on a miss.
    pub(in crate::stock) fn append(
        &mut self,
        stroke: Stroke,
        scope: Option<Bounds>,
        budget: &mut Budget<'_>,
    ) -> Result<(Bounds, f64), Stop> {
        if let Some(failed) = self.failed {
            return Err(failed);
        }
        self.failed = Some(Stop::Unknown(Reason::History));
        budget.charge(0)?;
        let chord = stroke.chord()?;
        let error = chord.uncertainty(&stroke.profile);
        self.include_uncertainty(error);
        let bounds = chord.profile_bounds(&stroke.profile, self.bounds());
        if let Some(window) = scope {
            // A partial index must never carry a reusable history identity.
            self.digest = None;
            if !bounds.intersects(window) {
                budget.charge(stroke.profile.bands.len() + 1)?;
                self.failed = None;
                return Ok((bounds, error));
            }
        }
        let count = self.forest.as_ref().map_or(0, |t| t.len);
        let next = count.checked_add(1).ok_or(Stop::Unknown(Reason::Memory))?;
        let pairs = count.trailing_ones() as usize;
        budget.charge(stroke.profile.bands.len() + pairs + 1)?;
        let orientation = Orientation::of(&stroke);
        let forest = self.forest.as_ref();
        let mut basis = forest
            .and_then(|f| f.basis.as_ref())
            .filter(|b| b.profile.same_tool(&stroke.profile))
            .cloned();
        let fixed = basis
            .as_ref()
            .is_some_and(|b| Orientation::of(b).agrees(orientation));
        // On a second identical orientation after an index change, start
        // a fresh full run. Otherwise a long new fixed-axis pass would
        // pay for every axis just because its first setup had another one.
        if !fixed
            && forest
                .and_then(|f| f.last_turn.as_ref())
                .is_some_and(|t| t.orientation.agrees(orientation))
        {
            basis = None;
        }
        let bytes = if fixed {
            size_of::<Span>()
        } else if basis.is_some() {
            size_of::<Turn>()
        } else {
            size_of::<Stroke>()
        };
        budget.reserve(ARC_HEADER + bytes + pairs * (ARC_HEADER + size_of::<[Tree; 2]>()))?;
        if self
            .forest
            .as_ref()
            .is_none_or(|t| Arc::strong_count(t) > 1)
        {
            budget.reserve(ARC_HEADER + size_of::<Forest>() + LEVELS * size_of::<Tree>())?;
            let mut roots = Vec::with_capacity(LEVELS);
            if let Some(forest) = &self.forest {
                roots.extend_from_slice(&forest.roots);
            }
            let basis = self.forest.as_ref().and_then(|f| f.basis.clone());
            self.forest = Some(Arc::new(Forest {
                len: count,
                roots,
                basis,
                last_turn: None,
            }));
        }
        if let Some(prior) = self.digest {
            let mut hash = Sha256::new();
            hash.update(b"chipwise/continuous/stroke/1");
            hash.update(prior);
            hash.update(stroke.profile.digest);
            stroke.profile.hash_motion(&mut hash);
            hash.update([stroke.cutting as u8]);
            for x in stroke
                .from
                .tip
                .into_iter()
                .chain(stroke.end)
                .chain(stroke.from.axis)
                .chain([stroke.error])
            {
                hash.update(x.to_le_bytes());
            }
            self.digest = Some(hash.finalize().into());
        }
        let forest = Arc::get_mut(self.forest.as_mut().unwrap()).unwrap();
        forest.last_turn = None;
        let items = if let Some(basis) = basis {
            let span = Span {
                basis,
                tip: stroke.from.tip,
                end: stroke.end,
                error: stroke.error,
                cutting: stroke.cutting,
            };
            if fixed {
                Items::Span(Arc::new(span))
            } else {
                let turn = Arc::new(Turn { span, orientation });
                forest.last_turn = Some(Arc::clone(&turn));
                Items::Turn(turn)
            }
        } else {
            let leaf = Arc::new(stroke);
            forest.basis = Some(Arc::clone(&leaf));
            Items::Leaf(leaf)
        };
        let mut tree = Tree { bounds, items };
        for _ in 0..pairs {
            let prior = forest.roots.pop().unwrap();
            tree = Tree {
                bounds: tree.bounds.union(prior.bounds),
                items: Items::Pair(Arc::new([prior, tree])),
            };
        }
        forest.len = next;
        forest.roots.push(tree);
        budget.charge(0)?;
        self.failed = None;
        Ok((bounds, error))
    }

    pub(in crate::stock) fn ready(&self, budget: &mut Budget<'_>) -> Result<(), Stop> {
        budget.charge(0)?;
        self.failed.map_or(Ok(()), Err)
    }

    /// Distinguish geometric absence from material removed in an earlier
    /// setup. A remount delegates to the source frame's original blank.
    pub fn classify_seed(&self, region: Bounds, budget: &mut Budget<'_>) -> Result<Class, Stop> {
        self.ready(budget)?;
        budget.charge(1)?;
        if !region.valid() {
            return Err(Stop::Invalid);
        }
        let class = self.seed.classify_seed(region, budget)?;
        budget.charge(0)?;
        Ok(class)
    }

    pub fn classify_oriented(
        &self,
        domain: Domain,
        budget: &mut Budget<'_>,
    ) -> Result<Class, Stop> {
        let envelope = domain.enclosure()?;
        let class = self.classify(envelope, budget)?;
        if !matches!(class, Class::Unknown(_)) || domain.local.min == domain.local.max {
            return Ok(class);
        }
        // A grazing segment's Cartesian box overlaps a curved side
        // to first order in length while radial clearance can vary
        // quadratically. A common plane over the actual segment can
        // exclude a stroke even when the box cannot. Require a full
        // seed proof and check every band, including noncutting moves.
        let segment = (0..3)
            .filter(|&i| domain.local.min[i] < domain.local.max[i])
            .count()
            == 1;
        let mut surviving = if segment && self.seed.classify(envelope, budget)? == Class::Solid {
            Some(Class::Solid)
        } else {
            None
        };
        if surviving.is_none()
            && domain
                .axes
                .iter()
                .all(|v| v.iter().filter(|&&x| x != 0.).count() == 1)
        {
            return Ok(class);
        }
        // A long diagonal rectangle may be inside one cut even while
        // its axis-aligned enclosure reaches material along both sides.
        // Bound the actual corners and increase the erosion by their
        // transformation uncertainty before using a single convex hull.
        // A segment has two distinct vertices, regardless of its axis.
        let count = if segment { 2 } else { 8 };
        budget.charge(count)?;
        let mut storage = [[0.; 3]; 8];
        let vertices = &mut storage[..count];
        let mut error = 0.0f64;
        for (i, v) in vertices.iter_mut().enumerate() {
            let p = Domain {
                local: Bounds::point(if segment && i == 1 {
                    domain.local.max
                } else {
                    domain.local.corner(i)
                }),
                ..domain
            }
            .enclosure()?;
            *v = p.center();
            let diameter = (0..3).fold(0.0f64, |s, j| {
                (s + (p.max[j] - p.min[j]).next_up()).next_up()
            });
            error = error.max(diameter);
        }
        let removed = self.search(envelope, budget, true, &mut |s, budget| {
            if !s.cutting && surviving.is_none() {
                return Ok(false);
            }
            let chord = s.chord()?.enlarged(error);
            for &b in s.profile.bands.iter() {
                budget.charge(1)?;
                if s.cutting && b.component == Component::Cutter && chord.contains_hull(b, vertices)
                {
                    return Ok(true);
                }
                if surviving.is_some() && !chord.excludes(b, envelope, 0.) {
                    match chord.segment_side(b, [vertices[0], vertices[1]]) {
                        bands::Side::Outside => {}
                        bands::Side::Uncertain => {
                            surviving = Some(Class::Unknown(Reason::Precision))
                        }
                        bands::Side::Overlap => surviving = None,
                    }
                }
            }
            Ok(false)
        })?;
        budget.charge(0)?;
        Ok(if removed {
            Class::Air
        } else {
            surviving.unwrap_or(class)
        })
    }

    pub fn classify(&self, region: Bounds, budget: &mut Budget<'_>) -> Result<Class, Stop> {
        self.classify_with(region, budget, true)
    }

    pub(super) fn classify_with(
        &self,
        region: Bounds,
        budget: &mut Budget<'_>,
        indexed: bool,
    ) -> Result<Class, Stop> {
        self.ready(budget)?;
        budget.charge(1)?;
        if !region.valid() {
            return Err(Stop::Invalid);
        }
        let Some(clipped) = self.bounds().intersection(region) else {
            return Ok(Class::Air);
        };
        let mut class = self.seed.classify(region, budget)?;
        if class != Class::Air {
            let mut previous = None;
            self.search(clipped, budget, indexed, &mut |s, budget| {
                let chord = s.chord()?;
                for &band in s.profile.bands.iter() {
                    budget.charge(1)?;
                    let active = s.cutting && band.component == Component::Cutter;
                    if !(active || class == Class::Solid) || chord.excludes(band, clipped, 0.) {
                        continue;
                    }
                    if active && chord.contains(band, clipped) {
                        class = Class::Air;
                        return Ok(true);
                    }
                    if active && clipped.min != clipped.max {
                        let candidate = seam::Candidate { chord, band };
                        if let Some(first) = previous {
                            budget.charge(2)?;
                            if seam::joint_cover(first, candidate, clipped) {
                                class = Class::Air;
                                return Ok(true);
                            }
                        }
                        previous = Some(candidate);
                    }
                    if class == Class::Solid {
                        class = Class::Unknown(if active {
                            Reason::Boundary
                        } else {
                            Reason::Contact
                        });
                    }
                }
                Ok(false)
            })?;
        }
        budget.charge(0)?;
        Ok(class)
    }

    /// Sufficient proof for an entire closed box from one earlier cutting
    /// layer. False is inconclusive. Use [Self::classify] for a general
    /// query, including the original solid, remounts and adjoining cuts.
    ///
    /// A whole-cell query can skip a subtree unless its union box contains
    /// *all* of the cell. Look for earlier broad cuts first. A subsequent
    /// operation can remove material but cannot put it back.
    pub fn removed_by_one(&self, region: Bounds, budget: &mut Budget<'_>) -> Result<bool, Stop> {
        self.ready(budget)?;
        budget.charge(1)?;
        if !region.valid() {
            return Err(Stop::Invalid);
        }
        let mut contains = |stroke: &Stroke, budget: &mut Budget<'_>| {
            if !stroke.cutting {
                return Ok(false);
            }
            let chord = stroke.chord()?;
            for &band in stroke.profile.bands.iter() {
                budget.charge(1)?;
                if band.component == Component::Cutter && chord.contains(band, region) {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        let removed = self.earliest(region, budget, [true; 3], &mut contains)?;
        budget.charge(0)?;
        Ok(removed)
    }

    /// Search the oldest cuts first. Require whole-box containment on
    /// selected axes only. A union of narrow cuts can use ordinary
    /// intersection, while a bore must span the transverse projection.
    /// This only proposes candidates. The caller proves actual coverage.
    pub(super) fn earliest(
        &self,
        region: Bounds,
        budget: &mut Budget<'_>,
        span: [bool; 3],
        test: &mut impl FnMut(&Stroke, &mut Budget<'_>) -> Result<bool, Stop>,
    ) -> Result<bool, Stop> {
        if let Some(forest) = &self.forest {
            for tree in &forest.roots {
                if tree.search::<true>(region, budget, Some(span), test)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub(super) fn search(
        &self,
        region: Bounds,
        budget: &mut Budget<'_>,
        indexed: bool,
        test: &mut impl FnMut(&Stroke, &mut Budget<'_>) -> Result<bool, Stop>,
    ) -> Result<bool, Stop> {
        if let Some(forest) = &self.forest {
            for tree in forest.roots.iter().rev() {
                if tree.search::<false>(region, budget, indexed.then_some([false; 3]), test)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

impl Tree {
    fn visit(&self, visit: &mut dyn FnMut(usize, usize) -> bool) {
        match &self.items {
            Items::Leaf(stroke) => {
                if visit(
                    Arc::as_ptr(stroke) as usize,
                    ARC_HEADER + size_of::<Stroke>(),
                ) {
                    let b = &stroke.profile.bands;
                    visit(b.as_ptr() as usize, ARC_HEADER + size_of_val(b.as_ref()));
                }
            }
            Items::Span(span) => {
                // Its full basis is visited in chronological order before
                // this leaf, even when a fork shares that earlier subtree.
                visit(Arc::as_ptr(span) as usize, ARC_HEADER + size_of::<Span>());
            }
            Items::Turn(turn) => {
                visit(Arc::as_ptr(turn) as usize, ARC_HEADER + size_of::<Turn>());
            }
            Items::Pair(pair) => {
                if visit(
                    Arc::as_ptr(pair) as usize,
                    ARC_HEADER + size_of::<[Tree; 2]>(),
                ) {
                    pair[0].visit(visit);
                    pair[1].visit(visit);
                }
            }
        }
    }

    fn search<const OLDEST: bool>(
        &self,
        region: Bounds,
        budget: &mut Budget<'_>,
        span: Option<[bool; 3]>,
        test: &mut impl FnMut(&Stroke, &mut Budget<'_>) -> Result<bool, Stop>,
    ) -> Result<bool, Stop> {
        budget.charge(1)?;
        if let Some(span) = span
            && (!self.bounds.intersects(region)
                || OLDEST
                    && (0..3).any(|i| {
                        span[i]
                            && (self.bounds.min[i] > region.min[i]
                                || self.bounds.max[i] < region.max[i])
                    }))
        {
            return Ok(false);
        }
        match &self.items {
            Items::Leaf(stroke) => test(stroke, budget),
            Items::Span(span) => test(&span.stroke(), budget),
            Items::Turn(turn) => test(&turn.stroke(), budget),
            Items::Pair(pair) => {
                let [a, b] = if OLDEST { [0, 1] } else { [1, 0] };
                Ok(pair[a].search::<OLDEST>(region, budget, span, test)?
                    || pair[b].search::<OLDEST>(region, budget, span, test)?)
            }
        }
    }
}

#[cfg(test)]
mod tests;
