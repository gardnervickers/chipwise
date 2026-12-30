//! Continuous stock starts from the original solid and a complete removal
//! prefix. The sampled grid, even when empty, is never an input here.
//! Geometry is the ideal input in millimetres. No physical registration
//! error or unprovided CAD-to-tessellation tolerance is assumed.
use super::{
    PartMesh, Point, PoseMove, StockShape, StockSource, SweptStock, Tool, Transform,
    planning::ProfileSlab,
    proof::{Bounds, Budget, Class, Prefix, Profile, Reason, Seed, Stop, Stroke},
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) mod interval;
mod mesh;

pub use mesh::{mesh, mesh_until, triangles_until};

struct Blank {
    shape: StockShape,
    bounds: Bounds,
}

/// Construct the exact analytic seed. The enclosure of a capped cylinder
/// accounts for arithmetic error independently of the dexel lattice.
pub fn shape(shape: StockShape) -> Option<Prefix> {
    let (min, max) = shape.bounds().ok()?;
    let bounds = match shape {
        StockShape::Box { .. } => Bounds { min, max },
        StockShape::Cylinder { start, end, radius } => {
            if !interval::representable(Bounds { min, max }) || radius > 1e40 {
                return None;
            }
            interval::cylinder_bounds(start, end, radius)
        }
    };
    interval::representable(bounds).then(|| Prefix::new(Arc::new(Blank { shape, bounds })))
}

fn fingerprint(tag: &[u8], values: impl IntoIterator<Item = f64>) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(tag);
    for value in values {
        hash.update(value.to_le_bytes());
    }
    hash.finalize().into()
}

impl Seed for Blank {
    fn bounds(&self) -> Bounds {
        self.bounds
    }

    fn support(&self, direction: Point) -> Option<f64> {
        match self.shape {
            StockShape::Box { .. } => interval::box_support(self.bounds, direction),
            StockShape::Cylinder { start, end, radius } => {
                interval::support(start, end, radius, direction)
            }
        }
    }

    fn classify(&self, b: Bounds, budget: &mut Budget<'_>) -> Result<Class, Stop> {
        budget.charge(1)?;
        if !b.valid() {
            return Err(Stop::Invalid);
        }
        if !b.intersects(self.bounds) {
            return Ok(Class::Air);
        }
        Ok(match self.shape {
            StockShape::Box { min, max } => {
                if (0..3).all(|i| b.min[i] > min[i] && b.max[i] < max[i]) {
                    Class::Solid
                } else {
                    Class::Unknown(Reason::Boundary)
                }
            }
            StockShape::Cylinder { start, end, radius } if interval::representable(b) => {
                interval::cylinder(start, end, radius, b)
            }
            _ => Class::Unknown(Reason::Numeric),
        })
    }

    fn fingerprint(&self) -> Option<[u8; 32]> {
        Some(match self.shape {
            StockShape::Box { min, max } => fingerprint(b"box/v1", min.into_iter().chain(max)),
            StockShape::Cylinder { start, end, radius } => {
                fingerprint(b"cylinder/v1", start.into_iter().chain(end).chain([radius]))
            }
        })
    }

    fn uncertainty(&self) -> Option<f64> {
        Some(0.)
    }
}

struct Mount {
    previous: Prefix,
    new_to_previous: Transform,
    registration_mm: f64,
    bounds: Bounds,
}

/// Additional retained allocation for an uncut remount.
pub const MOUNT_BYTES: usize = size_of::<Mount>() + 2 * size_of::<usize>();

/// Reuse the actual preceding solid in its own frame, without sampling or
/// carrying a replay grid. The supplied proper rigid transformation, as
/// stored, defines the exact new-to-previous coordinate law. An uncertain
/// registration is outside this model. Bound recursion for query and drop.
pub fn remount(previous: &Prefix, new_to_previous: Transform) -> Option<Prefix> {
    remount_with_error(previous, new_to_previous, 0.)
}

/// As [remount], with a guaranteed upper bound in the previous frame on
/// the displacement of every mapped point. For uncertain rigid placement
/// the caller must include the angular error over the entire stock, not
/// just the shift of the origin. Do not supply a finite bound if unknown.
pub fn remount_with_error(
    previous: &Prefix,
    new_to_previous: Transform,
    registration_mm: f64,
) -> Option<Prefix> {
    if !previous.is_complete()
        || previous.seed_depth() >= 32
        || !(0.0..=1e40).contains(&registration_mm)
    {
        return None;
    }
    let bounds = interval::from_prior(new_to_previous, expand(previous.bounds(), registration_mm))?;
    Some(Prefix::new(Arc::new(Mount {
        previous: previous.clone(),
        new_to_previous,
        registration_mm,
        bounds,
    })))
}

fn expand(b: Bounds, error: f64) -> Bounds {
    if error == 0. {
        return b;
    }
    Bounds {
        min: b.min.map(|x| (x - error).next_down()),
        max: b.max.map(|x| (x + error).next_up()),
    }
}

impl Mount {
    fn in_prior(&self, b: Bounds, budget: &mut Budget<'_>, original: bool) -> Result<Class, Stop> {
        budget.charge(1)?;
        if !b.valid() {
            return Err(Stop::Invalid);
        }
        if !b.intersects(self.bounds) {
            return Ok(Class::Air);
        }
        if !interval::representable(b) {
            return Ok(Class::Unknown(Reason::Numeric));
        }
        let old = expand(
            interval::to_prior(self.new_to_previous, b),
            self.registration_mm,
        );
        if original {
            self.previous.classify_seed(old, budget)
        } else {
            self.previous.classify(old, budget)
        }
    }
}

impl Seed for Mount {
    fn bounds(&self) -> Bounds {
        self.bounds
    }

    fn classify(&self, b: Bounds, budget: &mut Budget<'_>) -> Result<Class, Stop> {
        self.in_prior(b, budget, false)
    }

    fn classify_seed(&self, b: Bounds, budget: &mut Budget<'_>) -> Result<Class, Stop> {
        self.in_prior(b, budget, true)
    }

    fn depth(&self) -> usize {
        self.previous.seed_depth() + 1
    }

    fn visit_shared_allocations(&self, visit: &mut dyn FnMut(usize, usize) -> bool) {
        self.previous.visit_shared_allocations(visit);
    }

    fn fingerprint(&self) -> Option<[u8; 32]> {
        let mut hash = Sha256::new();
        hash.update(b"mount/v1");
        hash.update(self.registration_mm.to_le_bytes());
        hash.update(self.previous.fingerprint()?);
        hash.update(fingerprint(b"new-to-previous", self.new_to_previous));
        Some(hash.finalize().into())
    }

    fn uncertainty(&self) -> Option<f64> {
        // The Gram matrix differs from identity by at most 3e-9 in
        // infinity norm. Inflate the displacement by an upper bound on
        // the inverse spectral norm of this floating point rotation.
        let previous = self.previous.uncertainty()?;
        let e = if previous == 0. || self.registration_mm == 0. {
            previous + self.registration_mm
        } else {
            (previous + self.registration_mm).next_up()
        };
        if !e.is_finite() {
            return None;
        }
        if e == 0. || super::StockWindow::supports_remount(self.new_to_previous) {
            return Some(e);
        }
        let enlarged = (e * (1. + 1e-8)).next_up();
        enlarged.is_finite().then_some(enlarged)
    }
}

impl StockSource<'_> {
    /// Continuous starting material, if the complete incoming source
    /// survives. A previous sampled simulation without its motion adapter
    /// does not supply a proof of which stock was removed.
    pub fn proof(&self) -> Option<Prefix> {
        self.bind(&mut Budget::new(16_000_000, 32 << 20, &|| false))
    }

    fn bind(&self, budget: &mut Budget<'_>) -> Option<Prefix> {
        budget.charge(1).ok()?;
        match self {
            Self::Shape(blank) => {
                budget
                    .reserve(size_of::<Blank>() + 2 * size_of::<usize>())
                    .ok()?;
                shape(*blank)
            }
            Self::Mesh(surface) => mesh_until(surface, budget).ok()?,
            Self::Transferred(t) => {
                budget.reserve(MOUNT_BYTES).ok()?;
                remount(t.previous.proof()?, t.transform)
            }
        }
    }
}

impl SweptStock {
    /// The continuous history, independent of grid resolution. Raw machine
    /// replays need a separate adapter for the controller motion law.
    /// Pose replays retain at most 32 MiB of additional evidence per
    /// stage. On exhaustion none of that stage can certify a transfer.
    /// Use [Prefix::visit_shared_allocations] to charge its allocations.
    pub fn proof(&self) -> Option<&Prefix> {
        self.proof.as_ref()
    }
}

pub(super) fn posed(
    source: &StockSource<'_>,
    moves: &[PoseMove],
    tools: &BTreeMap<u32, Tool>,
    canceled: &AtomicBool,
) -> Option<Prefix> {
    let stop = || canceled.load(Ordering::Relaxed);
    let mut budget = Budget::new(16_000_000, 32 << 20, &stop);
    let mut prefix = source.bind(&mut budget)?;
    append(&mut prefix, moves, false, 0., &mut budget, |id, budget| {
        Profile::new_in(tools.get(&id).ok_or(Stop::Invalid)?, budget)
    })
    .ok()?;
    Some(prefix)
}

pub(super) fn planning(
    previous: Option<&SweptStock>,
    blank: StockShape,
    surface: Option<&PartMesh>,
    moves: &[PoseMove],
    slabs: &BTreeMap<u32, Vec<ProfileSlab>>,
    inset: Option<f64>,
    exact: Option<(&crate::tool::RevolvedTool, f64)>,
) -> Option<Prefix> {
    let mut prefix = match (previous, surface) {
        (Some(stock), _) => stock.proof()?.clone(),
        (None, Some(surface)) => mesh(surface)?,
        (None, None) => shape(blank)?,
    };
    if moves.is_empty() {
        return Some(prefix);
    }
    let mut budget = Budget::new(usize::MAX, usize::MAX, &|| false);
    if let Some((tool, error)) = exact {
        append(&mut prefix, moves, true, error, &mut budget, |_, _| {
            Profile::from_revolved(tool)
        })
        .ok()?;
    } else {
        append(&mut prefix, moves, false, inset?, &mut budget, |id, _| {
            Profile::from_slabs(slabs.get(&id).ok_or(Stop::Invalid)?, 0.)
        })
        .ok()?;
    }
    Some(prefix)
}

/// Continue an exact single-assembly planning history. Every timed leg of
/// the canonical path is required, including any return omitted by a grid
/// sweep. The caller bounds tip chord and post displacement together in mm.
/// On failure the incoming prefix remains available for an independent retry.
pub fn continue_assembly<'a>(
    mut prefix: Prefix,
    moves: impl IntoIterator<Item = &'a PoseMove>,
    assembly: &chipwise_cutter::Assembly,
    error: f64,
    budget: &mut Budget<'_>,
) -> Result<Prefix, Stop> {
    budget.charge(0)?;
    if !prefix.is_complete() || !error.is_finite() || error < 0. {
        return Err(Stop::Invalid);
    }
    append(&mut prefix, moves, true, error, budget, |_, budget| {
        Profile::from_assembly_in(assembly, budget)
    })?;
    budget.charge(0)?;
    Ok(prefix)
}

fn append<'a>(
    prefix: &mut Prefix,
    moves: impl IntoIterator<Item = &'a PoseMove>,
    single_assembly: bool,
    error: f64,
    budget: &mut Budget<'_>,
    mut prepare: impl FnMut(u32, &mut Budget<'_>) -> Result<Profile, Stop>,
) -> Result<(), Stop> {
    let mut current: Option<(u32, Profile)> = None;
    for movement in moves {
        budget.charge(1)?;
        // A single-assembly path may skip the ray intersection of exact
        // cycle withdrawals. Retain every leg in the continuous history.
        let Some(tool) = movement.tool.or(single_assembly.then_some(1)) else {
            // The general pose API permits tool-less positioning only.
            if !movement.rapid {
                return Err(Stop::Invalid);
            }
            continue;
        };
        if current.as_ref().is_none_or(|(id, _)| *id != tool) {
            current = Some((tool, prepare(tool, budget)?));
        }
        let profile = current
            .as_ref()
            .ok_or(Stop::Invalid)?
            .1
            .clone()
            .with_turn(movement.from.axis, movement.to.axis)?;
        let stroke = Stroke {
            profile,
            from: movement.from,
            end: movement.to.tip,
            error,
            cutting: !movement.rapid,
        };
        prefix.push(stroke, budget)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
