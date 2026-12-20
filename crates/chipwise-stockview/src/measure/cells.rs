//! Evidence over selected cells of one caller-defined partition.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_geom::{Aabb3, Point3, PointIn, Vec3, VecIn};
use chipwise_trig::hypot;

use crate::{Occupancy, PlaneFrame, Result, StockError, StockView};

/// Local u, v, w interval indices.
pub type Cell = [usize; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Truth {
    Yes,
    No,
    Unknown,
}

impl Truth {
    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::No, _) | (_, Self::No) => Self::No,
            (Self::Yes, Self::Yes) => Self::Yes,
            _ => Self::Unknown,
        }
    }

    fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Yes, _) | (_, Self::Yes) => Self::Yes,
            (Self::No, Self::No) => Self::No,
            _ => Self::Unknown,
        }
    }
}

impl From<bool> for Truth {
    fn from(value: bool) -> Self {
        if value { Self::Yes } else { Self::No }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    Enclosure,
    CuttingHistory,
    BoundaryDistance,
    AnalyticBox,
    Provider,
    Unresolved,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Support {
    /// Every owned point is in the modeled material.
    pub full: Truth,
    /// No owned point is in the modeled material.
    pub empty: Truth,
    /// Material occupies nonzero three-dimensional volume.
    pub positive: Truth,
    /// Inclusive lower and upper volume bounds, in mm³.
    pub volume_mm3: [f64; 2],
}

impl Support {
    fn empty() -> Self {
        Self {
            full: Truth::No,
            empty: Truth::Yes,
            positive: Truth::No,
            volume_mm3: [0.0; 2],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellEvidence {
    pub centre: Point3,
    /// Raw part-frame centre classification.
    pub sample: Occupancy,
    pub basis: Basis,
    pub support: Support,
}

/// Immutable evidence from one incoming stock view. All cells use the same
/// local partition. Each axis owns [low, high), including its outermost cell.
#[derive(Debug)]
pub struct Cells {
    frame: PlaneFrame,
    edges: [Vec<f64>; 3],
    sampling_error_mm: f64,
    sampling_pitch_mm: Option<f64>,
    measured: BTreeMap<Cell, CellEvidence>,
}

/// Measure the requested cells. A native material vote alone leaves support
/// unknown, even when the centre is inside the material.
pub fn cells(
    stock: &dyn StockView,
    frame: PlaneFrame,
    edges: [&[f64]; 3],
    sites: &[Cell],
) -> Result<Cells> {
    if edges.iter().any(|axis| {
        axis.len() < 2
            || axis.iter().any(|edge| !edge.is_finite())
            || axis.windows(2).any(|pair| pair[0] >= pair[1])
    }) {
        return Err(StockError::InvalidInput(
            "Cell edges must increase strictly and be finite",
        ));
    }
    let sites: BTreeSet<Cell> = sites.iter().copied().collect();
    if sites
        .iter()
        .any(|site| (0..3).any(|axis| site[axis] >= edges[axis].len() - 1))
    {
        return Err(StockError::InvalidInput(
            "Cell index is outside the partition",
        ));
    }
    let sampling_error_mm = stock.sampling_error();
    let sampling_pitch_mm = stock.sampling_pitch();
    if !sampling_error_mm.is_finite()
        || sampling_error_mm < 0.0
        || sampling_pitch_mm.is_some_and(|p| !p.is_finite() || p <= 0.0)
    {
        return Err(StockError::InvalidInput("Invalid stock sampling precision"));
    }

    let transform = CellTransform::new(frame)?;
    let pending = sites
        .into_iter()
        .map(|site| {
            let local =
                std::array::from_fn(|axis| [edges[axis][site[axis]], edges[axis][site[axis] + 1]]);
            Geometry::new(&transform, local).map(|geometry| (site, local, geometry))
        })
        .collect::<Result<Vec<_>>>()?;

    let mut measured = BTreeMap::new();
    if !pending.is_empty() {
        let enclosure = stock.material_bounds();
        if enclosure.is_some_and(|b| !b.min.is_finite() || !b.max.is_finite() || b.is_empty()) {
            return Err(StockError::InvalidInput("Invalid material enclosure"));
        }
        let centres: Vec<_> = pending
            .iter()
            .map(|(_, _, geometry)| geometry.centre)
            .collect();
        let samples = stock.occupied_batch(&centres);
        if samples.len() != centres.len() {
            return Err(StockError::InvalidInput(
                "Stock returned the wrong number of cell samples",
            ));
        }
        for ((site, local, geometry), sample) in pending.into_iter().zip(samples) {
            let sample = sample?;
            if sample
                .distance_lower_bound_mm
                .is_some_and(|d| !d.is_finite() || d < 0.0)
            {
                return Err(StockError::InvalidInput("Invalid stock boundary distance"));
            }
            let certificate = stock
                .cell_support(&frame, local)?
                .map(|(basis, support)| geometry.validate(basis, support))
                .transpose()?;
            let (basis, support) =
                geometry.evidence(stock, certificate, enclosure, sample, sampling_error_mm)?;
            measured.insert(
                site,
                CellEvidence {
                    centre: geometry.centre,
                    sample,
                    basis,
                    support,
                },
            );
        }
    }
    Ok(Cells {
        frame,
        edges: edges.map(<[f64]>::to_vec),
        sampling_error_mm,
        sampling_pitch_mm,
        measured,
    })
}

impl Cells {
    pub fn frame(&self) -> PlaneFrame {
        self.frame
    }

    pub fn edges(&self) -> [&[f64]; 3] {
        self.edges.each_ref().map(Vec::as_slice)
    }

    pub fn sampling_error_mm(&self) -> f64 {
        self.sampling_error_mm
    }

    pub fn sampling_pitch_mm(&self) -> Option<f64> {
        self.sampling_pitch_mm
    }

    pub fn get(&self, site: Cell) -> Option<&CellEvidence> {
        self.measured.get(&site)
    }

    /// Reduce disjoint cells, counting repeated indices once.
    pub fn union(&self, sites: &[Cell]) -> Result<Support> {
        let sites = self.checked_sites(sites)?;
        let mut result = Support {
            full: Truth::Yes,
            ..Support::empty()
        };
        for site in sites {
            let support = self.measured[&site].support;
            result.full = result.full.and(support.full);
            result.empty = result.empty.and(support.empty);
            result.positive = result.positive.or(support.positive);
            let [lo, hi] = result.volume_mm3;
            let [add_lo, add_hi] = support.volume_mm3;
            result.volume_mm3 = [sum_bounds(lo, add_lo)?[0], sum_bounds(hi, add_hi)?[1]];
        }
        Ok(result)
    }

    /// Whether all requested support and clearance conditions hold together.
    pub fn requires(&self, full: &[Cell], empty: &[Cell]) -> Result<Truth> {
        let full = self.checked_sites(full)?;
        let empty = self.checked_sites(empty)?;
        if !full.is_disjoint(&empty) {
            return Ok(Truth::No);
        }
        let full = full.iter().map(|site| self.measured[site].support.full);
        let empty = empty.iter().map(|site| self.measured[site].support.empty);
        Ok(full.chain(empty).fold(Truth::Yes, Truth::and))
    }

    fn checked_sites(&self, sites: &[Cell]) -> Result<BTreeSet<Cell>> {
        if sites.iter().any(|site| !self.measured.contains_key(site)) {
            return Err(StockError::InvalidInput("Cell was not measured"));
        }
        Ok(sites.iter().copied().collect())
    }
}

struct CellTransform {
    frame: PlaneFrame,
    origin: Point3,
    /// For each part axis, the source axis and its sign.
    signed_axes: Option<[(usize, f64); 3]>,
}

impl CellTransform {
    fn new(frame: PlaneFrame) -> Result<Self> {
        let origin = frame.apply_point(PointIn::new(Point3::ZERO)).into_inner();
        let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|v| frame.apply_vec(VecIn::new(v)).into_inner());
        if !origin.is_finite() || axes.iter().any(|axis| !axis.is_finite()) {
            return Err(StockError::InvalidInput("Invalid cell frame"));
        }

        let signed_axes = (|| {
            let mut result = [(0, 0.0); 3];
            let mut used = [false; 3];
            for (source, axis) in axes.into_iter().enumerate() {
                let part = (0..3).find(|&part| axis[part].abs() == 1.0)?;
                if used[part] || (0..3).any(|other| other != part && axis[other] != 0.0) {
                    return None;
                }
                result[part] = (source, axis[part]);
                used[part] = true;
            }
            Some(result)
        })();
        Ok(Self {
            frame,
            origin,
            signed_axes,
        })
    }

    fn registered(&self, local: [[f64; 2]; 3]) -> Result<Option<RegisteredCell>> {
        let Some(axes) = self.signed_axes else {
            return Ok(None);
        };
        let mut cell = RegisteredCell {
            hull: Aabb3::empty(),
            owns_low: [false; 3],
            exact: true,
        };
        for (part, (source, sign)) in axes.into_iter().enumerate() {
            let [lo, hi] = local[source];
            let [lo, hi] = if sign > 0.0 { [lo, hi] } else { [-hi, -lo] };
            let lo = sum_bounds(self.origin[part], lo)?;
            let hi = sum_bounds(self.origin[part], hi)?;
            cell.hull.min[part] = lo[0];
            cell.hull.max[part] = hi[1];
            cell.exact &= lo[0] == lo[1] && hi[0] == hi[1];
            cell.owns_low[part] = sign > 0.0;
        }
        Ok(Some(cell))
    }
}

struct RegisteredCell {
    hull: Aabb3,
    owns_low: [bool; 3],
    exact: bool,
}

pub(crate) fn analytic_box_support(
    frame: PlaneFrame,
    local: [[f64; 2]; 3],
    blank: Aabb3,
) -> Result<Option<(Basis, Support)>> {
    if local
        .iter()
        .any(|&[lo, hi]| !lo.is_finite() || !hi.is_finite() || lo >= hi)
    {
        return Err(StockError::InvalidInput(
            "Cell edges must increase strictly and be finite",
        ));
    }
    let transform = CellTransform::new(frame)?;
    transform
        .registered(local)?
        .filter(|cell| cell.exact)
        .map(|cell| {
            let mut support = box_support(cell, blank)?;
            let capacity = volume(local)?;
            if support.full == Truth::Yes {
                support.volume_mm3 = capacity;
            } else {
                support.volume_mm3[1] = support.volume_mm3[1].min(capacity[1]);
            }
            Ok((Basis::AnalyticBox, support))
        })
        .transpose()
}

struct Geometry {
    centre: Point3,
    hull: Aabb3,
    capacity: [f64; 2],
}

impl Geometry {
    fn new(transform: &CellTransform, local: [[f64; 2]; 3]) -> Result<Self> {
        let capacity = volume(local)?;
        let point = |local| {
            transform
                .frame
                .apply_point(PointIn::new(local))
                .into_inner()
        };
        let centre = point(Point3::from_array(local.map(|[lo, hi]| lo.midpoint(hi))));
        if !centre.is_finite() {
            return Err(ARITHMETIC);
        }
        let hull = if let Some(registered) = transform.registered(local)? {
            registered.hull
        } else {
            let mut hull = Aabb3::empty();
            let lo = Point3::from_array(local.map(|pair| pair[0]));
            let hi = Point3::from_array(local.map(|pair| pair[1]));
            for corner in corners(Aabb3 { min: lo, max: hi }) {
                let world = point(corner);
                if !world.is_finite() {
                    return Err(ARITHMETIC);
                }
                hull.include_point(world);
            }
            // Quaternion application, translation and quaternion normalization
            // round relative to the input magnitudes, including cancellations.
            let scale = lo
                .abs()
                .max(hi.abs())
                .max(transform.origin.abs())
                .max_element()
                .max(1.0);
            hull = hull.expanded((64.0 * f64::EPSILON * scale).next_up());
            hull.min = Point3::from_array(hull.min.to_array().map(f64::next_down));
            hull.max = Point3::from_array(hull.max.to_array().map(f64::next_up));
            hull
        };
        if hull.is_empty() {
            return Err(ARITHMETIC);
        }
        Ok(Self {
            centre,
            hull,
            capacity,
        })
    }

    fn validate(&self, basis: Basis, mut support: Support) -> Result<(Basis, Support)> {
        let [lo, hi] = support.volume_mm3;
        let bad = StockError::InvalidInput("Invalid cell support certificate");
        if basis == Basis::Unresolved
            || !lo.is_finite()
            || !hi.is_finite()
            || lo < 0.0
            || lo > hi
            || hi > self.capacity[1]
        {
            return Err(bad);
        }

        let zero = lo == 0.0;
        let positive = hi > 0.0;
        let full = positive && hi >= self.capacity[0];
        let cases = [
            ([Truth::No, Truth::Yes, Truth::No], zero),
            ([Truth::No, Truth::No, Truth::No], zero),
            ([Truth::No, Truth::No, Truth::Yes], positive),
            ([Truth::Yes, Truth::No, Truth::Yes], full),
        ];
        let given = [support.full, support.empty, support.positive];
        let mut feasible = cases.into_iter().filter_map(|(facts, possible)| {
            (possible
                && facts
                    .into_iter()
                    .zip(given)
                    .all(|(fact, given)| compatible(fact, given)))
            .then_some(facts)
        });
        let first = feasible.next().ok_or(bad)?;
        [support.full, support.empty, support.positive] =
            feasible.fold(first, |mut shared, facts| {
                for (shared, fact) in shared.iter_mut().zip(facts) {
                    if *shared != fact {
                        *shared = Truth::Unknown;
                    }
                }
                shared
            });

        if support.full == Truth::Yes {
            support.volume_mm3[0] = lo.max(self.capacity[0]);
        }
        if support.empty == Truth::Yes || support.positive == Truth::No {
            support.volume_mm3 = [0.0; 2];
        }
        Ok((basis, support))
    }

    fn evidence(
        &self,
        stock: &dyn StockView,
        certificate: Option<(Basis, Support)>,
        enclosure: Option<Aabb3>,
        sample: Occupancy,
        sampling_error: f64,
    ) -> Result<(Basis, Support)> {
        if let Some((basis, support)) = certificate
            && (support.full == Truth::Yes || support.empty == Truth::Yes)
        {
            if support.full == Truth::Yes
                && enclosure.is_none_or(|bounds| !bounds.intersects(&self.hull))
            {
                return Err(StockError::InvalidInput(
                    "Contradictory cell support proofs",
                ));
            }
            return Ok((basis, support));
        }
        if let Some((basis, support)) =
            self.generic_evidence(stock, enclosure, sample, sampling_error)
        {
            if let Some((_, certified)) = certificate
                && (!compatible(support.full, certified.full)
                    || !compatible(support.empty, certified.empty)
                    || !compatible(support.positive, certified.positive)
                    || support.volume_mm3[0] > certified.volume_mm3[1]
                    || certified.volume_mm3[0] > support.volume_mm3[1])
            {
                return Err(StockError::InvalidInput(
                    "Contradictory cell support proofs",
                ));
            }
            return Ok((basis, support));
        }
        Ok(certificate.unwrap_or((
            Basis::Unresolved,
            Support {
                full: Truth::Unknown,
                empty: Truth::Unknown,
                positive: Truth::Unknown,
                volume_mm3: [0.0, self.capacity[1]],
            },
        )))
    }

    fn generic_evidence(
        &self,
        stock: &dyn StockView,
        enclosure: Option<Aabb3>,
        sample: Occupancy,
        sampling_error: f64,
    ) -> Option<(Basis, Support)> {
        if enclosure.is_none_or(|bounds| !bounds.intersects(&self.hull)) {
            return Some((Basis::Enclosure, Support::empty()));
        }
        if stock.cutting_history_covers(&corners(self.hull)) {
            return Some((Basis::CuttingHistory, Support::empty()));
        }
        if sampling_error == 0.0
            && let Some(distance) = sample.distance_lower_bound_mm
            && self.within_radius(distance)
        {
            let support = if sample.inside {
                Support {
                    full: Truth::Yes,
                    empty: Truth::No,
                    positive: Truth::Yes,
                    volume_mm3: self.capacity,
                }
            } else {
                Support::empty()
            };
            return Some((Basis::BoundaryDistance, support));
        }
        None
    }

    fn within_radius(&self, radius: f64) -> bool {
        let offsets = (self.centre - self.hull.min)
            .abs()
            .max((self.hull.max - self.centre).abs());
        let reach = hypot(hypot(offsets.x, offsets.y), offsets.z);
        let reserve = 64.0 * f64::EPSILON * reach.max(self.centre.abs().max_element()).max(1.0);
        radius > reach + reserve
    }
}

fn corners(bounds: Aabb3) -> [Point3; 8] {
    std::array::from_fn(|index| {
        Point3::from_array(std::array::from_fn(|axis| {
            if index & (1 << axis) == 0 {
                bounds.min[axis]
            } else {
                bounds.max[axis]
            }
        }))
    })
}

fn compatible(left: Truth, right: Truth) -> bool {
    left == right || left == Truth::Unknown || right == Truth::Unknown
}

fn box_support(cell: RegisteredCell, blank: Aabb3) -> Result<Support> {
    let mut full = true;
    let mut overlap = [[0.0; 2]; 3];
    for (axis, overlap) in overlap.iter_mut().enumerate() {
        let lo = cell.hull.min[axis];
        let hi = cell.hull.max[axis];
        full &= blank.min[axis] <= lo && hi <= blank.max[axis];
        let cut_lo = lo.max(blank.min[axis]);
        let cut_hi = hi.min(blank.max[axis]);
        let meets_owned_face = if cell.owns_low[axis] {
            cut_lo != hi
        } else {
            cut_lo != lo
        };
        if cut_lo > cut_hi || (cut_lo == cut_hi && !meets_owned_face) {
            return Ok(Support::empty());
        }
        *overlap = [cut_lo, cut_hi];
    }
    Ok(Support {
        full: full.into(),
        empty: Truth::No,
        positive: overlap.into_iter().all(|[lo, hi]| lo < hi).into(),
        volume_mm3: volume(overlap)?,
    })
}

const ARITHMETIC: StockError = StockError::LimitExceeded("Cell evidence arithmetic exceeds range");

/// FastTwoSum: the residual gives the direction of rounding, including ties.
fn sum_bounds(a: f64, b: f64) -> Result<[f64; 2]> {
    let (large, small) = if a.abs() >= b.abs() { (a, b) } else { (b, a) };
    let sum = large + small;
    if !sum.is_finite() {
        return Err(ARITHMETIC);
    }
    rounded(sum, small - (sum - large))
}

fn product_bounds(a: f64, b: f64) -> Result<[f64; 2]> {
    if a == 0.0 || b == 0.0 {
        return Ok([0.0; 2]);
    }
    if a == 1.0 || b == 1.0 {
        return Ok([a * b; 2]);
    }
    let product = a * b;
    if !product.is_finite() {
        return Err(ARITHMETIC);
    }
    // A binary64 product can use 106 significand bits. Below this scale the
    // FMA residual can underflow, so zero cannot establish exactness.
    if product < 2.0_f64.powi(-968) {
        return Ok([product.next_down().max(0.0), product.next_up()]);
    }
    rounded(product, a.mul_add(b, -product))
}

fn rounded(value: f64, error: f64) -> Result<[f64; 2]> {
    finite_bounds([
        if error < 0.0 {
            value.next_down()
        } else {
            value
        },
        if error > 0.0 { value.next_up() } else { value },
    ])
}

fn finite_bounds(bounds: [f64; 2]) -> Result<[f64; 2]> {
    if bounds.iter().all(|v| v.is_finite()) {
        Ok(bounds)
    } else {
        Err(ARITHMETIC)
    }
}

fn volume(intervals: [[f64; 2]; 3]) -> Result<[f64; 2]> {
    let mut volume = [1.0; 2];
    for [lo, hi] in intervals {
        let [width_lo, width_hi] = sum_bounds(hi, -lo)?;
        volume = [
            product_bounds(volume[0], width_lo)?[0],
            product_bounds(volume[1], width_hi)?[1],
        ];
    }
    Ok(volume)
}
