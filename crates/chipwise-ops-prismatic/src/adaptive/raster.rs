//! Incremental chart-space clearing, based on the cleared-area kernel in spike S2.
//!
//! The signed raster is a search accelerator. The section geometry certifies
//! centre chords, and exact accepted sweeps refine load estimates near the
//! zero contour. Entry and linking supply their accepted cutting sweeps in
//! execution order.

use std::{
    cell::Cell,
    f64::consts::{FRAC_PI_2, PI},
};

use chipwise_geom::{Aabb2, Point2, Vec2, plane2d::Region2};

const MAX_NODES: usize = 8_000_000;
const ANGLES: usize = 32;
const VERIFY_ANGLES: usize = 96;
// Allow angular sampling error near the tangent on each side of the heading.
const DIRECTION_TOLERANCE: f64 = PI / 180.0;
const LOAD_SAMPLING_MARGIN: f64 = 3.0 * PI / 180.0;
const SWEEPS_PER_BLOCK: usize = 16;
const CENTRE_TILE_CELLS: i32 = 2;

#[derive(Clone, Copy)]
struct Capsule {
    start: Point2,
    end: Point2,
    direction: Vec2,
    inv_length_squared: f64,
}

impl Capsule {
    fn new(start: Point2, end: Point2) -> Self {
        let direction = end - start;
        let length_squared = direction.length_squared();
        Self {
            start,
            end,
            direction,
            inv_length_squared: if length_squared > 0.0 {
                length_squared.recip()
            } else {
                0.0
            },
        }
    }

    fn distance_squared(self, point: Point2) -> f64 {
        let delta = point - self.start;
        let t = (delta.dot(self.direction) * self.inv_length_squared).clamp(0.0, 1.0);
        (delta - self.direction * t).length_squared()
    }
}

struct SweepBlock {
    bounds: Aabb2,
    indices: [usize; SWEEPS_PER_BLOCK],
    len: usize,
}

impl SweepBlock {
    fn push(&mut self, index: usize, bounds: Aabb2) {
        self.bounds = self.bounds.union(&bounds);
        self.indices[self.len] = index;
        self.len += 1;
    }
}

struct Tile {
    stock_clearance: f64,
    centre_clearance: f64,
    sweeps: Vec<SweepBlock>,
}

/// Supplies signed clearances in physical millimetres, positive on the
/// material side and the legal centre side respectively. Both distances
/// must be 1-Lipschitz in the scaled coordinates. For a periodic chart, the
/// queries include adjacent images and do not treat the seam as a boundary.
pub(super) trait SectionGeometry {
    fn bounds(&self) -> Aabb2;
    fn stock_clearance(&self, at: Point2) -> f64;
    fn centre_clearance(&self, at: Point2) -> f64;
    fn centre_clearance_within(&self, at: Point2, limit: f64) -> f64 {
        self.centre_clearance(at).clamp(-limit, limit)
    }
    fn period(&self) -> Option<f64> {
        None
    }
    /// Transverse physical stretch at the active shell of a uniform chart.
    fn stretch(&self) -> Vec2 {
        Vec2::ONE
    }
}

struct PlanarSection<'a> {
    stock: &'a Region2,
    centre_domain: &'a Region2,
    bounds: Aabb2,
}

impl SectionGeometry for PlanarSection<'_> {
    fn bounds(&self) -> Aabb2 {
        self.bounds
    }

    fn stock_clearance(&self, at: Point2) -> f64 {
        self.stock.signed_clearance(at)
    }

    fn centre_clearance(&self, at: Point2) -> f64 {
        self.centre_domain.signed_clearance(at)
    }

    fn centre_clearance_within(&self, at: Point2, limit: f64) -> f64 {
        self.centre_domain.signed_clearance_within(at, limit)
    }
}

pub(super) struct Raster<'a> {
    section: Box<dyn SectionGeometry + 'a>,
    scale: Vec2,
    period: Option<f64>,
    radius: f64,
    turn_radius: f64,
    preferred: f64,
    limit: f64,
    min_length: f64,
    climb: bool,
    origin: Point2,
    spacing: Vec2,
    pitch: f64,
    cell_radius: f64,
    coordinate_roundoff: f64,
    size: [i32; 2],
    signed: Vec<f64>,
    // Coarse tiles cache fixed section bounds and short capsules in their
    // original commit order. Few queries need the exact narrow phase.
    bin_spacing: Vec2,
    bins_x: i32,
    bins_y: i32,
    bins: Vec<Tile>,
    tile_uncertainty: f64,
    centre_tiles: Vec<Cell<f64>>,
    centre_tile_size: [i32; 2],
    centre_tile_uncertainty: f64,
    sweeps: Vec<Capsule>,
    angles: [Vec2; ANGLES + 1],
    verify_angles: [Vec2; VERIFY_ANGLES + 1],
    positive_nodes: usize,
}

#[derive(Clone, Copy)]
struct Candidate {
    end: Point2,
    turn: f64,
    load: f64,
    score: f64,
}

impl<'a> Raster<'a> {
    pub(super) fn new(
        stock: &'a Region2,
        centre_domain: &'a Region2,
        radius: f64,
        stepover: f64,
        engagement_angle: f64,
        climb: bool,
        tolerance: f64,
    ) -> Result<Self, String> {
        Self::from_section(
            PlanarSection {
                stock,
                centre_domain,
                bounds: stock.bounds().union(&centre_domain.bounds()),
            },
            radius,
            stepover,
            engagement_angle,
            climb,
            tolerance,
        )
    }

    /// A local pass only samples material within the cutter's padded reach
    /// of its centre domain. The stock section still answers exact queries.
    pub(super) fn new_local(
        stock: &'a Region2,
        centre_domain: &'a Region2,
        radius: f64,
        stepover: f64,
        engagement_angle: f64,
        climb: bool,
        tolerance: f64,
    ) -> Result<Self, String> {
        Self::from_section(
            PlanarSection {
                stock,
                centre_domain,
                bounds: centre_domain.bounds(),
            },
            radius,
            stepover,
            engagement_angle,
            climb,
            tolerance,
        )
    }

    pub(super) fn from_section(
        section: impl SectionGeometry + 'a,
        radius: f64,
        stepover: f64,
        engagement_angle: f64,
        climb: bool,
        tolerance: f64,
    ) -> Result<Self, String> {
        let scale = section.stretch();
        let bounds = section.bounds();
        let period = section.period();
        if !(radius.is_finite()
            && radius > 0.0
            && stepover.is_finite()
            && stepover > 0.0
            && engagement_angle.is_finite()
            && engagement_angle > 0.0
            && engagement_angle <= PI
            && tolerance.is_finite()
            && tolerance > 0.0
            && scale.is_finite()
            && scale.min_element() > 0.0
            && bounds.min.is_finite()
            && bounds.max.is_finite()
            && !bounds.is_empty()
            && period.is_none_or(|p| p.is_finite() && p > 0.0))
        {
            return Err(
                "Invalid stock bounds, chart metric or adaptive cutting parameters.".into(),
            );
        }

        let pitch = (radius / 22.0).min(stepover * 0.45);
        let mut spacing = Vec2::splat(pitch) / scale;
        let padding = Vec2::splat(radius * 1.2) / scale;
        let mut origin = bounds.min - padding;
        let mut counts = ((bounds.extent() + 2.0 * padding) / spacing).ceil() + Vec2::ONE;
        if let Some(period) = period {
            origin.y = bounds.min.y;
            counts.y = (period / spacing.y).ceil().max(2.0);
            spacing.y = period / counts.y;
        }
        if !counts.is_finite()
            || counts.min_element() < 2.0
            || counts.x * counts.y > MAX_NODES as f64
            || origin.x + spacing.x == origin.x
            || origin.y + spacing.y == origin.y
        {
            return Err("Adaptive stock raster exceeds its resolution or memory limit.".into());
        }

        let size = [counts.x as i32, counts.y as i32];
        // Keep fewer unrelated sweeps in planar tiles. A stamp still visits
        // every tile overlapped by its full capsule and the signed-field band.
        let bin_width = if period.is_none() {
            radius / 2.0
        } else {
            radius
        };
        let bins_x = (counts.x * spacing.x * scale.x / bin_width).ceil() as i32;
        let bins_y = (counts.y * spacing.y * scale.y / bin_width).ceil() as i32;
        let bin_spacing = Vec2::new(
            bin_width / scale.x,
            period.map_or(bin_width / scale.y, |p| p / f64::from(bins_y)),
        );
        let mut bins = Vec::with_capacity(bins_x as usize * bins_y as usize);
        for y in 0..bins_y {
            for x in 0..bins_x {
                let centre =
                    origin + Vec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5) * bin_spacing;
                bins.push(Tile {
                    stock_clearance: section.stock_clearance(centre),
                    centre_clearance: section.centre_clearance(centre),
                    sweeps: Vec::new(),
                });
            }
        }
        // A tile centre bounds each signed distance throughout the tile by
        // its physical half-diagonal, rounded outward for chart arithmetic.
        let coordinate_bound = bounds.min.abs().max(bounds.max.abs()) * scale;
        let roundoff = 32.0 * f64::EPSILON * (coordinate_bound.max_element() + radius);
        let tile_uncertainty = (bin_spacing * scale).length() * 0.5 + roundoff;
        let centre_tile_size = if period.is_none() {
            size.map(|n| (n + CENTRE_TILE_CELLS - 1) / CENTRE_TILE_CELLS)
        } else {
            [0; 2]
        };
        let centre_tile_uncertainty =
            (spacing * scale).length() * (f64::from(CENTRE_TILE_CELLS) * 0.5) + roundoff;
        let arc = |i: usize, count: usize| {
            let angle = -FRAC_PI_2 + PI * i as f64 / count as f64;
            let (sin, cos) = angle.sin_cos();
            Vec2::new(cos, sin)
        };
        let step_angle = (1.0 - stepover / radius).clamp(-1.0, 1.0).acos();
        let mut raster = Self {
            section: Box::new(section),
            scale,
            period,
            radius,
            turn_radius: radius / 2.0,
            // Leave margin for interpolation and for overload between chord samples.
            preferred: engagement_angle.min(step_angle) * 0.93,
            limit: (engagement_angle * 1.1).min(PI - 0.5_f64.to_radians())
                - (engagement_angle * 0.075).min(LOAD_SAMPLING_MARGIN),
            min_length: (tolerance * 0.0625).max(radius * 1e-6),
            climb,
            origin,
            spacing,
            pitch: (spacing * scale).max_element(),
            cell_radius: (spacing * scale).length() * 0.5,
            coordinate_roundoff: roundoff,
            size,
            signed: Vec::with_capacity(size[0] as usize * size[1] as usize),
            bin_spacing,
            bins_x,
            bins_y,
            bins,
            tile_uncertainty,
            centre_tiles: vec![
                Cell::new(f64::NAN);
                (centre_tile_size[0] * centre_tile_size[1]) as usize
            ],
            centre_tile_size,
            centre_tile_uncertainty,
            sweeps: Vec::new(),
            angles: std::array::from_fn(|i| arc(i, ANGLES)),
            verify_angles: std::array::from_fn(|i| arc(i, VERIFY_ANGLES)),
            positive_nodes: 0,
        };
        raster.initialize_stock(2.0 * pitch);
        Ok(raster)
    }

    fn initialize_stock(&mut self, band: f64) {
        for y in 0..self.size[1] {
            for x in 0..self.size[0] {
                let node = self.node(x, y);
                let value = match self.tile(node) {
                    Some(tile) if tile.stock_clearance - self.tile_uncertainty >= band => band,
                    Some(tile) if tile.stock_clearance + self.tile_uncertainty <= -band => -band,
                    _ => self.section.stock_clearance(node).clamp(-band, band),
                };
                self.positive_nodes += usize::from(value > 0.0);
                self.signed.push(value);
            }
        }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        if !(0..self.size[0]).contains(&x) {
            return None;
        }
        let y = if self.period.is_some() {
            y.rem_euclid(self.size[1])
        } else if (0..self.size[1]).contains(&y) {
            y
        } else {
            return None;
        };
        Some((y * self.size[0] + x) as usize)
    }

    fn bin(&self, x: i32, y: i32) -> Option<usize> {
        if !(0..self.bins_x).contains(&x) {
            return None;
        }
        let y = if self.period.is_some() {
            y.rem_euclid(self.bins_y)
        } else if (0..self.bins_y).contains(&y) {
            y
        } else {
            return None;
        };
        Some((y * self.bins_x + x) as usize)
    }

    fn tile(&self, point: Point2) -> Option<&Tile> {
        let bin = ((point - self.origin) / self.bin_spacing)
            .floor()
            .as_ivec2();
        self.bin(bin.x, bin.y).map(|index| &self.bins[index])
    }

    fn wrap(&self, mut point: Point2) -> Point2 {
        if let Some(period) = self.period {
            point.y = self.origin.y + (point.y - self.origin.y).rem_euclid(period);
        }
        point
    }

    fn node(&self, x: i32, y: i32) -> Point2 {
        self.origin + Vec2::new(x.into(), y.into()) * self.spacing
    }

    fn value(&self, x: i32, y: i32) -> f64 {
        self.index(x, y).map_or(-self.pitch, |i| self.signed[i])
    }

    #[cfg(test)]
    fn sample(&self, at: Point2) -> f64 {
        self.sample_with_sign::<false>(at).0
    }

    /// Return the bilinear sample and, inside the refinement band, a sign
    /// when the nearest node certifies it by the distance field's Lipschitz
    /// bound. The caller must still refine distances at a sign change.
    fn sample_with_sign<const PROBE: bool>(&self, at: Point2) -> (f64, Option<f64>) {
        let point = (self.wrap(at) - self.origin) / self.spacing;
        // Truncation is floor on the positive grid. Probes outside the
        // padded raster still need the ordinary signed floor.
        let cell = if point.min_element() >= 0.0 {
            point
        } else {
            point.floor()
        };
        let [x, y] = cell.as_ivec2().to_array();
        let fx = point.x - f64::from(x);
        let fy = point.y - f64::from(y);
        let interior = x >= 0 && y >= 0 && x + 1 < self.size[0] && y + 1 < self.size[1];
        let [a, b, c, d] = if interior {
            let row = (y * self.size[0] + x) as usize;
            let next = row + self.size[0] as usize;
            [
                self.signed[row],
                self.signed[row + 1],
                self.signed[next],
                self.signed[next + 1],
            ]
        } else {
            [
                self.value(x, y),
                self.value(x + 1, y),
                self.value(x, y + 1),
                self.value(x + 1, y + 1),
            ]
        };
        let sample = (a + (b - a) * fx) * (1.0 - fy) + (c + (d - c) * fx) * fy;
        if !PROBE || !interior || self.period.is_some() || sample.abs() > self.cell_radius {
            return (sample, None);
        }
        // Clamp-to-band initialization and minimum with each swept capsule
        // preserve the sign and 1-Lipschitz bound at grid nodes. Stay clear
        // of tangencies and coordinate roundoff when accepting the sign.
        let nearest = if fy <= 0.5 {
            if fx <= 0.5 { a } else { b }
        } else if fx <= 0.5 {
            c
        } else {
            d
        };
        let limit = nearest.abs() - 4.0 * self.coordinate_roundoff;
        let offset = Vec2::new(fx.min(1.0 - fx), fy.min(1.0 - fy)) * self.spacing * self.scale;
        let sign = (limit > 0.0 && offset.length_squared() < limit * limit).then_some(nearest);
        (sample, sign)
    }

    fn exact_material(&self, at: Point2) -> f64 {
        self.refine_material(at, -2.0 * self.pitch, f64::INFINITY)
    }

    fn refine_material(&self, at: Point2, lower: f64, upper: f64) -> f64 {
        let point = self.wrap(at);
        let Some(tile) = self.tile(point) else {
            return self.section.stock_clearance(point).min(upper);
        };
        let stock_lower_bound = tile.stock_clearance - self.tile_uncertainty;
        // Away from the incoming boundary the sweep may be closer than any
        // point of that boundary. Defer the exact section query in that case.
        let defer = self.period.is_none() && stock_lower_bound > 0.0;
        let mut stock = if defer {
            tile.stock_clearance + self.tile_uncertainty
        } else {
            self.section.stock_clearance(point)
        }
        .min(upper);
        if stock <= 0.0 {
            return stock;
        }
        let physical = point * self.scale;
        stock = if let Some(period) = self.period {
            self.closest_swept::<true>(tile, physical, stock, lower, period * self.scale.y)
        } else {
            self.closest_swept::<false>(tile, physical, stock, lower, 0.0)
        };
        if defer && stock > stock_lower_bound {
            stock = stock.min(self.section.stock_clearance(point));
        }
        stock
    }

    /// Sign-only arc probes need a containment test. Distance refinement
    /// remains necessary at tangencies and for the interpolated zero crossing.
    fn material_present(&self, at: Point2) -> bool {
        let refine = || self.refine_material(at, 0.0, self.min_length) > 0.0;
        if self.period.is_some() {
            return refine();
        }
        let Some(tile) = self.tile(at) else {
            return self.section.stock_clearance(at) > 0.0;
        };
        if tile.stock_clearance - self.tile_uncertainty <= 0.0
            && self.section.stock_clearance(at) <= 0.0
        {
            return false;
        }
        let physical = at * self.scale;
        let guard = 4.0 * self.coordinate_roundoff;
        let inner = (self.radius - guard).max(0.0);
        let outer = self.radius + guard;
        let inner_squared = inner * inner;
        let outer_squared = outer * outer;
        for block in tile.sweeps.iter().rev() {
            let offset = (block.bounds.min - physical).max(physical - block.bounds.max);
            if offset.max_element() > outer {
                continue;
            }
            if offset.min_element() > 0.0 && offset.length_squared() > outer_squared {
                continue;
            }
            for &index in block.indices[..block.len].iter().rev() {
                let distance = self.sweeps[index].distance_squared(physical);
                if distance < inner_squared {
                    return false;
                }
                if distance <= outer_squared {
                    return refine();
                }
            }
        }
        true
    }

    fn closest_swept<const PERIODIC: bool>(
        &self,
        tile: &Tile,
        point: Point2,
        mut stock: f64,
        lower: f64,
        span: f64,
    ) -> f64 {
        let mut reach = self.radius + stock;
        let mut reach_squared = reach * reach;
        let guard = 4.0 * self.coordinate_roundoff;
        for block in tile.sweeps.iter().rev() {
            if !PERIODIC {
                let offset = (block.bounds.min - point).max(point - block.bounds.max);
                if offset.max_element() > reach {
                    continue;
                }
                let guarded = reach + guard;
                if offset.min_element() > 0.0 && offset.length_squared() > guarded * guarded {
                    continue;
                }
            }
            for &index in block.indices[..block.len].iter().rev() {
                let capsule = self.sweeps[index];
                let mut q = point;
                if PERIODIC {
                    let mid = capsule.start.y + capsule.direction.y / 2.0;
                    q.y += ((mid - q.y) / span).round() * span;
                }
                let distance2 = capsule.distance_squared(q);
                if distance2 < reach_squared {
                    // Most capsules miss the probe. Recompute the bound only
                    // on a hit, keeping the square root off the search path.
                    stock = distance2.sqrt() - self.radius;
                    if stock <= lower {
                        return stock;
                    }
                    reach = self.radius + stock;
                    reach_squared = reach * reach;
                }
            }
        }
        stock
    }

    #[cfg(test)]
    fn material(&self, at: Point2, precise: bool) -> f64 {
        let value = self.sample(at);
        // A bilinear interpolation of 1-Lipschitz samples differs from the
        // actual field by at most the physical half-diagonal of a cell.
        if precise && value.abs() <= self.cell_radius {
            self.exact_material(at)
        } else {
            value
        }
    }

    /// Keep paths in an open component at or above one tool radius.
    pub(super) fn set_open_component(&mut self, open: bool) {
        self.turn_radius = if open { self.radius } else { self.radius / 2.0 };
    }

    /// A narrower stepover leaves room to join thin strips without
    /// lowering the immersion of a wide side cut.
    pub(super) fn narrow_stepover(&self) -> bool {
        // Half a radius of radial immersion corresponds to a 60° contact arc.
        self.preferred <= 60.0_f64.to_radians() * 0.93
    }

    /// The hard engagement cap in radians, inclusive of the specified margin.
    pub(super) fn limit(&self) -> f64 {
        self.limit
    }

    /// Commit the sweep of a previously accepted constant-level chord.
    /// Returns the number of newly cleared raster nodes.
    pub(super) fn stamp(&mut self, from: Point2, to: Point2) -> usize {
        let mut removed = 0;
        // Keep indexed capsules short so each periodic bin needs at most one
        // image of a stored sweep. Split long straight wall passes as well.
        let length = ((to - from) * self.scale).length();
        let max_length = self
            .period
            .map_or(self.radius, |p| self.radius.min(p * self.scale.y / 4.0));
        let segments = (length / max_length).ceil().max(1.0) as usize;
        for i in 0..segments {
            let a = from.lerp(to, i as f64 / segments as f64);
            let b = from.lerp(to, (i + 1) as f64 / segments as f64);
            removed += self.stamp_capsule(a, b);
        }
        self.positive_nodes -= removed;
        removed
    }

    fn stamp_capsule(&mut self, from: Point2, to: Point2) -> usize {
        let a = self.wrap(from);
        let b = a + (to - from);
        let capsule = Capsule::new(a * self.scale, b * self.scale);
        let band = 2.0 * self.pitch;
        let padding = Vec2::splat(self.radius + band) / self.scale;
        let min = a.min(b) - padding;
        let max = a.max(b) + padding;
        let first = ((min - self.origin) / self.spacing).ceil().as_ivec2();
        let last = ((max - self.origin) / self.spacing).floor().as_ivec2();
        let mut removed = 0;
        let x0 = first.x.max(0);
        let x1 = last.x.min(self.size[0] - 1);
        let roundoff = 16.0 * f64::EPSILON * (self.radius + band);
        if x0 <= x1 {
            for y in first.y..=last.y {
                let Some(row) = self.index(x0, y) else {
                    continue;
                };
                let chart_height = (self.origin.y + f64::from(y) * self.spacing.y) * self.scale.y;
                for x in x0..=x1 {
                    let previous = &mut self.signed[row + (x - x0) as usize];
                    if *previous <= -band {
                        continue;
                    }
                    let chart_width =
                        (self.origin.x + f64::from(x) * self.spacing.x) * self.scale.x;
                    let distance_squared =
                        capsule.distance_squared(Point2::new(chart_width, chart_height));
                    // Skip the square root when the old distance wins,
                    // with room for rounding around the comparison.
                    let threshold = self.radius + *previous + roundoff;
                    if distance_squared > threshold * threshold {
                        continue;
                    }
                    let value = (distance_squared.sqrt() - self.radius).max(-band);
                    if value < *previous {
                        removed += usize::from(value <= 0.0 && *previous > 0.0);
                        *previous = value;
                    }
                }
            }
        }
        let first = ((min - self.origin) / self.bin_spacing).floor().as_ivec2();
        let last = ((max - self.origin) / self.bin_spacing).floor().as_ivec2();
        let index = self.sweeps.len();
        self.sweeps.push(capsule);
        let bounds = Aabb2 {
            min: capsule.start.min(capsule.end),
            max: capsule.start.max(capsule.end),
        };
        for y in first.y..=last.y {
            for x in first.x.max(0)..=last.x.min(self.bins_x - 1) {
                if let Some(bin) = self.bin(x, y) {
                    let blocks = &mut self.bins[bin].sweeps;
                    if let Some(block) = blocks.last()
                        && block.indices[block.len - 1] == index
                    {
                        continue;
                    }
                    if blocks
                        .last()
                        .is_none_or(|block| block.len == SWEEPS_PER_BLOCK)
                    {
                        blocks.push(SweepBlock {
                            bounds,
                            indices: [0; SWEEPS_PER_BLOCK],
                            len: 0,
                        });
                    }
                    blocks.last_mut().unwrap().push(index, bounds);
                }
            }
        }
        removed
    }

    /// A certified bound suffices when the exact clearance is outside the
    /// range that affects a decision. Query the section in the boundary band.
    fn centre_clearance(&self, at: Point2, low: f64, high: f64) -> f64 {
        let point = self.wrap(at);
        let decide = |clearance: f64, uncertainty| {
            let lower = clearance - uncertainty;
            let upper = clearance + uncertainty;
            if lower >= high {
                Some(lower)
            } else if upper < low {
                Some(upper)
            } else {
                None
            }
        };
        if let Some(distance) = self
            .tile(point)
            .and_then(|tile| decide(tile.centre_clearance, self.tile_uncertainty))
        {
            return distance;
        }
        // Steering repeatedly queries the same narrow strips next to the
        // wall. Lazily refine those tiles against the exact section once.
        // Ambiguous queries still use the exact clearance at their point.
        if self.period.is_none() {
            let spacing = self.spacing * f64::from(CENTRE_TILE_CELLS);
            let indices = ((point - self.origin) / spacing).floor().as_ivec2();
            let [x, y] = indices.to_array();
            if (0..self.centre_tile_size[0]).contains(&x)
                && (0..self.centre_tile_size[1]).contains(&y)
            {
                let cell = &self.centre_tiles[(y * self.centre_tile_size[0] + x) as usize];
                let mut clearance = cell.get();
                if clearance.is_nan() {
                    let centre = self.origin + (indices.as_dvec2() + Vec2::splat(0.5)) * spacing;
                    clearance = self.section.centre_clearance(centre);
                    cell.set(clearance);
                }
                if let Some(distance) = decide(clearance, self.centre_tile_uncertainty) {
                    return distance;
                }
            }
        }
        // Callers use only the sign and distances inside these thresholds.
        // Keep a positive search radius for queries that only need the sign.
        let limit = low.abs().max(high.abs()).max(self.min_length);
        self.section.centre_clearance_within(point, limit)
    }

    /// Reject any chord whose entire centre trajectory cannot be certified.
    /// Positive distances are from the exact boundary, not its raster image.
    pub(super) fn legal(&self, from: Point2, to: Point2) -> bool {
        if self.centre_clearance(from, 0.0, 0.0) < 0.0 || self.centre_clearance(to, 0.0, 0.0) < 0.0
        {
            return false;
        }
        self.legal_interval(from, to, ((to - from) * self.scale).length() * 0.5, 0)
    }

    fn legal_interval(&self, from: Point2, to: Point2, half_span: f64, depth: usize) -> bool {
        let middle = from.lerp(to, 0.5);
        let margin = self.centre_clearance(middle, 0.0, half_span);
        if margin >= half_span {
            return true;
        }
        if margin < 0.0 || half_span <= self.min_length || depth >= 16 {
            return false;
        }
        self.legal_interval(from, middle, half_span / 2.0, depth + 1)
            && self.legal_interval(middle, to, half_span / 2.0, depth + 1)
    }

    /// Certifies stay-down travel with the same accepted stock state. Grid
    /// nodes are used as covering disks with a physical half-cell radius.
    /// Reject ambiguous tangencies unless the chord is a known exact retrace.
    pub(super) fn swept_clear(&self, from: Point2, to: Point2) -> bool {
        if !self.legal(from, to) {
            return false;
        }
        let a = self.wrap(from);
        let b = a + (to - from);
        let capsule = Capsule::new(a * self.scale, b * self.scale);
        let length = ((to - from) * self.scale).length();
        let centre = self.wrap(from.lerp(to, 0.5));
        if self.section.stock_clearance(centre) <= -self.radius - length / 2.0 {
            return true;
        }
        if self.period.is_none()
            && self.sweeps.iter().rev().take(64).any(|sweep| {
                (sweep.start == capsule.start && sweep.end == capsule.end)
                    || (sweep.start == capsule.end && sweep.end == capsule.start)
            })
        {
            return true;
        }
        let half_cell = self.cell_radius;
        let padded = self.radius + half_cell;
        let padding = Vec2::splat(padded) / self.scale;
        let first = ((a.min(b) - padding - self.origin) / self.spacing)
            .ceil()
            .as_ivec2();
        let last = ((a.max(b) + padding - self.origin) / self.spacing)
            .floor()
            .as_ivec2();
        let padded_squared = padded * padded;
        for y in first.y..=last.y {
            for x in first.x..=last.x {
                let covered = self
                    .index(x, y)
                    .is_some_and(|i| self.signed[i] < -half_cell);
                if covered {
                    continue;
                }
                let point = self.node(x, y);
                if capsule.distance_squared(point * self.scale) > padded_squared {
                    continue;
                }
                if self.exact_material(point) > -half_cell {
                    return false;
                }
            }
        }
        true
    }

    fn arc_load<const N: usize, const PRECISE: bool>(
        &self,
        at: Point2,
        offsets: impl IntoIterator<Item = Vec2>,
    ) -> (f64, f64) {
        // Equal signs contribute either a full or an empty angular interval.
        // For a sign query, ignore capsules beyond a narrow positive band
        // and stop at the first capsule that contains the point. Refine both
        // endpoints to their actual distances only across a sign change.
        let mut samples = offsets.into_iter().map(|offset| {
            let point = at + offset;
            let (approximate, sign) = self.sample_with_sign::<PRECISE>(point);
            if PRECISE && approximate.abs() <= self.cell_radius {
                (
                    sign.unwrap_or_else(|| {
                        if self.material_present(point) {
                            1.0
                        } else {
                            0.0
                        }
                    }),
                    Some(point),
                )
            } else {
                (approximate, None)
            }
        });
        let exact = |(clearance, witness): (f64, Option<Point2>)| {
            witness.map_or(clearance, |point| self.exact_material(point))
        };
        let mut prior = samples.next().unwrap();
        let mut load = 0.0;
        let mut right = 0.0;
        for (i, next) in samples.enumerate() {
            let fraction = match (prior.0 > 0.0, next.0 > 0.0) {
                (true, true) => 1.0,
                (false, false) => 0.0,
                (true, false) => {
                    let material = exact(prior);
                    material / (material - exact(next))
                }
                (false, true) => {
                    let material = exact(next);
                    material / (material - exact(prior))
                }
            };
            load += fraction;
            if i < (N - 1) / 2 {
                right += fraction;
            }
            prior = next;
        }
        let increment = PI / (N - 1) as f64;
        (load * increment, right * increment)
    }

    fn arc_offsets<'b>(
        &'b self,
        heading: Vec2,
        samples: &'b [Vec2],
    ) -> impl Iterator<Item = Vec2> + 'b {
        let perp = heading.perp();
        samples
            .iter()
            .map(move |point| (heading * point.x + perp * point.y) * self.radius / self.scale)
    }

    /// Peak sampled forward-arc engagement along the proposed chord in
    /// radians, before entering its sweep into the stock state.
    #[cfg(test)]
    pub(super) fn engagement(&self, from: Point2, to: Point2) -> Option<f64> {
        self.chord_load(from, to, f64::INFINITY, false, 0.0)
    }

    pub(super) fn cutting_load(&self, from: Point2, to: Point2, limit: f64) -> Option<f64> {
        self.chord_load(from, to, limit, true, 0.0)
    }

    fn chord_load(
        &self,
        from: Point2,
        to: Point2,
        limit: f64,
        verify_direction: bool,
        minimum_mean: f64,
    ) -> Option<f64> {
        let delta = (to - from) * self.scale;
        let length = delta.length();
        if !length.is_finite() || length <= self.min_length {
            return None;
        }
        let intervals = (length / (self.pitch * 0.7)).ceil().max(3.0) as usize;
        let heading = delta / length;
        let interior = (0..intervals).map(|i| (i as f64 + 0.5) / intervals as f64);
        let positions = [1.0, 0.002].into_iter().chain(interior);
        let mut peak = 0.0_f64;
        let mut total = 0.0;
        let mut offsets = [Vec2::ZERO; VERIFY_ANGLES + 1];
        for (offset, point) in offsets
            .iter_mut()
            .zip(self.arc_offsets(heading, &self.verify_angles))
        {
            *offset = point;
        }
        let trace = xplat::near(from);
        if trace {
            eprintln!(
                "xplat    chord to {} heading {:016x},{:016x} length {:016x} intervals {intervals}",
                xplat::point(to),
                heading.x.to_bits(),
                heading.y.to_bits(),
                length.to_bits()
            );
            for (i, (angle, offset)) in self.verify_angles.iter().zip(&offsets).enumerate() {
                eprintln!(
                    "xplat     verify {i} angle {:016x},{:016x} offset {:016x},{:016x}",
                    angle.x.to_bits(),
                    angle.y.to_bits(),
                    offset.x.to_bits(),
                    offset.y.to_bits()
                );
            }
        }
        for (index, t) in positions.enumerate() {
            if trace {
                let at = from.lerp(to, t);
                eprintln!("xplat     t {:016x} at {}", t.to_bits(), xplat::point(at));
                for (i, offset) in offsets.iter().enumerate() {
                    let point = at + *offset;
                    let (approximate, sign) = self.sample_with_sign::<true>(point);
                    let near_band = approximate.abs() <= self.cell_radius;
                    let detail = if near_band {
                        format!(
                            " present {} exact {:016x} section {:016x}",
                            self.material_present(point),
                            self.exact_material(point).to_bits(),
                            self.section.stock_clearance(self.wrap(point)).to_bits()
                        )
                    } else {
                        String::new()
                    };
                    eprintln!(
                        "xplat      {i} point {} sample {:016x} sign {}{detail}",
                        xplat::point(point),
                        approximate.to_bits(),
                        sign.map_or("none".into(), |s| format!("{:016x}", s.to_bits()))
                    );
                }
            }
            let (load, right) = self
                .arc_load::<{ VERIFY_ANGLES + 1 }, true>(from.lerp(to, t), offsets.iter().copied());
            if trace {
                eprintln!(
                    "xplat     load {:016x} right {:016x}",
                    load.to_bits(),
                    right.to_bits()
                );
            }
            if verify_direction && self.direction_balance(load, right) < -DIRECTION_TOLERANCE {
                return None;
            }
            peak = peak.max(load);
            if peak > limit {
                return Some(peak);
            }
            if index >= 2 {
                total += load;
            }
        }
        (total >= minimum_mean * intervals as f64).then_some(peak)
    }

    // Viewed from the tool axis, clockwise spindle rotation climbs on the
    // right of travel. The chart frame keeps this rule under rigid indexing.
    fn direction_balance(&self, load: f64, right: f64) -> f64 {
        let balance = 2.0 * right - load;
        if self.climb { balance } else { -balance }
    }

    fn candidate(
        &self,
        from: Point2,
        previous: Option<Vec2>,
        heading: f64,
        turn: f64,
        length: f64,
        target: f64,
    ) -> Option<Candidate> {
        let (sin, cos) = heading.sin_cos();
        let tangent = Vec2::new(cos, sin);
        let chord = tangent * length;
        if let Some(prior) = previous {
            let scale = prior.length() * length;
            let sine = prior.perp_dot(chord).abs() / scale;
            // Twice the Menger radius is span / sin(turn). Reject a reversal
            // explicitly since it has zero area just like a straight chord.
            if (prior + chord).length() < 2.0 * self.turn_radius * sine
                || (sine < 1e-12 && prior.dot(chord) < 0.0)
            {
                return None;
            }
        }
        let end = from + chord / self.scale;
        // Only winners need the recursive exact chord certificate.
        let lookahead = (4.0 * length).min(self.turn_radius);
        let clearance = self.centre_clearance(end, 0.0, lookahead);
        if clearance < 0.0 {
            return None;
        }
        let (load, right) =
            self.arc_load::<{ ANGLES + 1 }, false>(end, self.arc_offsets(tangent, &self.angles));
        // Discard clearly reversed trials before refining their load. Leave
        // room for the coarse raster and verify the full chord at finer pitch.
        if self.direction_balance(load, right) < -2.0 * PI / ANGLES as f64 {
            return None;
        }
        let wrong_side = if self.climb { load - right } else { right };
        // In a narrow centre domain an otherwise good load can point into
        // a dead end too close to turn. Soft-score a short lookahead so a
        // legal cut at a wall can still win when there is no onward path.
        let wall_penalty = if clearance < lookahead {
            let ahead = end + tangent * lookahead / self.scale;
            let margin = self.centre_clearance(ahead, -lookahead, 0.0);
            (-margin / lookahead).clamp(0.0, 1.0) * 0.8
        } else {
            0.0
        };
        let score = (load - target).abs() + wrong_side * 0.2 + turn.abs() * 0.1 + wall_penalty;
        Some(Candidate {
            end,
            turn,
            load,
            score,
        })
    }

    /// A branch can only see new material in the annulus swept by the
    /// leading arc. Skip the heading search when the raster certifies
    /// that whole annulus was cleared by previous cuts.
    fn may_start_cut(&self, from: Point2, length: f64) -> bool {
        let from = self.wrap(from);
        let coordinate = ((from.abs() + self.origin.abs()) * self.scale).max_element();
        let roundoff = 32.0 * f64::EPSILON * (coordinate + self.radius);
        let guard = self.cell_radius + roundoff;
        let inner = (self.radius - guard).max(0.0);
        let outer = self.radius + length + guard;
        let padding = Vec2::splat(outer) / self.scale;
        let first = ((from - padding - self.origin) / self.spacing)
            .ceil()
            .as_ivec2();
        let last = ((from + padding - self.origin) / self.spacing)
            .floor()
            .as_ivec2();
        let columns = i64::from(last.x) - i64::from(first.x) + 1;
        let rows = i64::from(last.y) - i64::from(first.y) + 1;
        if first.x < 0
            || last.x >= self.size[0]
            || (self.period.is_none() && (first.y < 0 || last.y >= self.size[1]))
            || columns * rows > 10_000
        {
            return true;
        }
        let band = inner * inner..=outer * outer;
        for y in first.y..=last.y {
            let row = if self.period.is_some() {
                y.rem_euclid(self.size[1])
            } else {
                y
            };
            let offset = (row * self.size[0]) as usize;
            for x in first.x..=last.x {
                if self.signed[offset + x as usize] > -guard {
                    let delta = (self.node(x, y) - from) * self.scale;
                    if band.contains(&delta.length_squared()) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Advance at a bounded load and R/2 or greater three-point radius.
    /// Recovery uses the same search with a reduced target and floor.
    pub(super) fn step(
        &self,
        from: Point2,
        previous: Option<Point2>,
        recovery: bool,
    ) -> Option<Point2> {
        let chosen = self.step_inner(from, previous, recovery);
        if xplat::near(from) {
            eprintln!(
                "xplat step from {} prev {} recovery {recovery} -> {}",
                xplat::point(from),
                previous.map_or("none".into(), xplat::point),
                chosen.map_or("none".into(), xplat::point)
            );
        }
        chosen
    }

    fn step_inner(
        &self,
        from: Point2,
        previous: Option<Point2>,
        recovery: bool,
    ) -> Option<Point2> {
        let prior = previous
            .map(|p| (from - p) * self.scale)
            .filter(|direction| direction.length() > self.min_length);
        let base = prior.map_or(0.0, |p| p.y.atan2(p.x));
        let aim = if recovery {
            self.preferred * 0.68
        } else {
            self.preferred
        };
        // A restart has no established tangent. Leave load headroom where
        // the centre is constrained. On open edges with a narrow stepover,
        // start at the working immersion so the next pass can clear a strip.
        let narrow = self.narrow_stepover();
        let open = self.turn_radius == self.radius;
        let target = if prior.is_some() || (narrow && open) {
            aim
        } else if !narrow {
            aim * 0.60
        } else if recovery {
            aim * 0.90
        } else {
            aim * 0.95
        };
        let minimum = if recovery { 1.0 } else { 2.0_f64 }
            .to_radians()
            .min(target / 3.0);
        // Recovery often has to enter from a cut station beside a corner.
        // Keep the lighter target, but allow the full load cap at that join.
        let maximum = if recovery {
            self.limit()
        } else {
            self.limit().min(aim + 6.0_f64.to_radians())
        };
        let length = (self.radius / 12.0).min((self.pitch * 1.6).max(self.radius / 50.0));
        if prior.is_none() && !self.may_start_cut(from, length) {
            return None;
        }
        let admissible = |candidate: Candidate, minimum_mean| {
            let verdict = self.legal(from, candidate.end)
                && self
                    .chord_load(from, candidate.end, maximum, true, minimum_mean)
                    .is_some_and(|peak| (minimum..=maximum).contains(&peak));
            if xplat::near(from) {
                let legal = self.legal(from, candidate.end);
                let peak = self.chord_load(from, candidate.end, maximum, true, minimum_mean);
                eprintln!(
                    "xplat   try end {} legal {legal} peak {} mean {:016x} -> {verdict}",
                    xplat::point(candidate.end),
                    peak.map_or("none".into(), |p| format!("{:016x}", p.to_bits())),
                    f64::to_bits(minimum_mean)
                );
            }
            verdict
        };
        // Advance an established, nearly straight cut farther before another
        // steering search. A failed trial does not change the stock state.
        if !recovery && prior.is_some_and(|v| v.length() >= length * 0.9) {
            let long = (4.0 * length).min(self.radius / 3.0);
            if let Some(candidate) = self.candidate(from, prior, base, 0.0, long, target)
                && candidate.score <= 10.0_f64.to_radians()
                && candidate.load <= maximum
                && admissible(candidate, 0.0)
            {
                return Some(candidate.end);
            }
        }
        let factors = [4.0, 2.5, 1.0, 0.65, 0.45, 0.30, 0.20, 0.13, 0.08];
        let mut candidates = Vec::new();
        for factor in factors {
            if (recovery || !narrow) && factor > 1.0 {
                continue;
            }
            let length = length * factor;
            if length <= self.min_length {
                continue;
            }
            let (extent, count) = prior.map_or((PI, 24), |v| {
                (
                    ((v.length() + length) / (2.0 * self.turn_radius)).min(PI),
                    8,
                )
            });
            candidates.clear();
            candidates.reserve(count + 16);
            let mut last: Option<Candidate> = None;
            for i in 0..=count {
                let turn = extent * (2.0 * i as f64 / count as f64 - 1.0);
                let candidate = self.candidate(from, prior, base + turn, turn, length, target);
                if let (Some(a), Some(b)) = (last, candidate)
                    && (a.load > target) != (b.load > target)
                {
                    let (mut a, mut b) = (a, b);
                    for _ in 0..4 {
                        let turn = a.turn.midpoint(b.turn);
                        let Some(m) =
                            self.candidate(from, prior, base + turn, turn, length, target)
                        else {
                            break;
                        };
                        candidates.push(m);
                        if (m.load > target) == (a.load > target) {
                            a = m;
                        } else {
                            b = m;
                        }
                    }
                }
                if let Some(c) = candidate {
                    candidates.push(c);
                }
                last = candidate;
            }
            candidates.retain(|c| c.load > minimum / 2.0 && c.load < maximum + 0.14);
            candidates.sort_by(|a, b| a.score.total_cmp(&b.score));
            if xplat::near(from) {
                eprintln!(
                    "xplat  base {:016x} factor {factor} length {:016x} target {:016x} min {:016x} max {:016x}",
                    base.to_bits(), length.to_bits(), target.to_bits(), minimum.to_bits(), maximum.to_bits()
                );
                for c in &candidates {
                    eprintln!(
                        "xplat   turn {:016x} load {:016x} score {:016x} end {}",
                        c.turn.to_bits(), c.load.to_bits(), c.score.to_bits(), xplat::point(c.end)
                    );
                }
            }
            for &candidate in &candidates {
                // A high peak alone can hide a mostly empty long chord.
                // Feed across multiple steering steps only if the whole
                // chord sustains a useful load.
                let minimum_mean = if factor > 1.0 { aim * 0.58 } else { 0.0 };
                if admissible(candidate, minimum_mean) {
                    return Some(candidate.end);
                }
            }
        }
        None
    }

    /// Recognize a restart whose leading arc can sustain the main pass.
    pub(super) fn productive_restart(&self, from: Point2, to: Point2) -> bool {
        let heading = ((to - from) * self.scale).normalize();
        let (load, _) =
            self.arc_load::<{ ANGLES + 1 }, false>(to, self.arc_offsets(heading, &self.angles));
        load >= self.preferred * 0.45
    }

    /// Before returning to an earlier station, look for a forward chord
    /// across a short gap in the stock front. The longer reach can pick up
    /// the next strip without a separate approach to its upstream end.
    pub(super) fn join_next_strip(&self, from: Point2, previous: Point2) -> Option<Point2> {
        let prior = (from - previous) * self.scale;
        if prior.length() <= self.min_length {
            return None;
        }
        let base = prior.y.atan2(prior.x);
        let target = self.preferred;
        let minimum = target * 0.12;
        let maximum = self.limit().min(target + 6.0_f64.to_radians());
        let mut candidates = Vec::new();
        for length in [0.5, 1.0, 1.5].map(|factor| self.radius * factor) {
            let extent = ((prior.length() + length) / (2.0 * self.turn_radius)).min(FRAC_PI_2);
            for index in -6..=6 {
                let turn = extent * f64::from(index) / 6.0;
                if let Some(candidate) =
                    self.candidate(from, Some(prior), base + turn, turn, length, target)
                    && (minimum..=maximum).contains(&candidate.load)
                {
                    candidates.push(candidate);
                }
            }
        }
        candidates.sort_by(|a, b| a.score.total_cmp(&b.score));
        candidates.into_iter().find_map(|candidate| {
            (self.legal(from, candidate.end)
                && self
                    .cutting_load(from, candidate.end, maximum)
                    .is_some_and(|load| (minimum..=maximum).contains(&load)))
            .then_some(candidate.end)
        })
    }

    /// Find a new steering branch from a deterministic list of cleared poses.
    pub(super) fn next_start(
        &self,
        tracks: impl Iterator<Item = Point2>,
        recovery: bool,
    ) -> Option<(Point2, Point2)> {
        tracks
            .filter_map(|point| self.step(point, None, recovery).map(|next| (point, next)))
            .next()
    }

    /// A run shorter than one diameter can reach at most three radii
    /// from its start. Keep the station if any cell in that envelope
    /// could hold material beyond the allowance and coverage tolerance.
    pub(super) fn may_cut_remnant(
        &self,
        from: Point2,
        removable: &Region2,
        tolerance: f64,
    ) -> bool {
        if self.period.is_some() {
            return true;
        }
        let reach = 3.0 * self.radius;
        let stretch = self.scale.min_element();
        let roundoff = 32.0
            * f64::EPSILON
            * (((from.abs() + self.origin.abs()) * self.scale).max_element() + reach);
        let guard = self.cell_radius + roundoff;
        let bound = reach + guard;
        let padding = Vec2::splat(bound) / self.scale;
        let low = from - padding;
        let high = from + padding;
        let first = ((low - self.origin) / self.spacing).ceil().as_ivec2();
        let last = ((high - self.origin) / self.spacing).floor().as_ivec2();
        // A search extending beyond the raster cannot certify empty space.
        if first.x < 0 || first.y < 0 || last.x >= self.size[0] || last.y >= self.size[1] {
            return true;
        }
        const BLOCK: i32 = 8;
        for y in (first.y..=last.y).step_by(BLOCK as usize) {
            for x in (first.x..=last.x).step_by(BLOCK as usize) {
                let end_x = (x + BLOCK - 1).min(last.x);
                let end_y = (y + BLOCK - 1).min(last.y);
                let start = self.node(x, y);
                let end = self.node(end_x, end_y);
                let middle = start.midpoint(end);
                let extent = ((end - start) * self.scale).length() * 0.5 + roundoff;
                if ((middle - from) * self.scale).length_squared() > (bound + extent).powi(2) {
                    continue;
                }
                let clearance = removable.signed_clearance(middle) * stretch + guard;
                if clearance + extent <= tolerance {
                    continue;
                }
                for j in y..=end_y {
                    for i in x..=end_x {
                        if self.value(i, j) <= -guard {
                            continue;
                        }
                        let node = self.node(i, j);
                        if ((node - from) * self.scale).length_squared() <= bound * bound
                            && (clearance - extent > tolerance
                                || removable.signed_clearance(node) * stretch + guard > tolerance)
                        {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Whether a sampled material node remains in this component's reachable
    /// removal region. The margin excludes allowance-edge and tangent cells.
    /// This is a search heuristic. Features narrower than the lattice pitch
    /// are the responsibility of the independent coverage replay.
    pub(super) fn has_reachable_residue(
        &self,
        removable: &Region2,
        component: &Region2,
        clearance_margin: f64,
    ) -> bool {
        if self.positive_nodes == 0 {
            return false;
        }
        let reach = self.radius - clearance_margin;
        if reach <= 0.0 {
            return false;
        }
        let removal_bounds = removable.bounds();
        let component_bounds = component.bounds();
        let reach_padding = Vec2::splat(reach) / self.scale;
        let low = removal_bounds.min.max(component_bounds.min - reach_padding);
        let high = removal_bounds.max.min(component_bounds.max + reach_padding);
        if low.cmpgt(high).any() {
            return false;
        }
        let first = ((low - self.origin) / self.spacing).ceil().as_ivec2();
        let last = ((high - self.origin) / self.spacing).floor().as_ivec2();
        let columns = first.x.max(0)..=last.x.min(self.size[0] - 1);
        // Region2 clearance is in chart coordinates. Scaling by the
        // minimum stretch keeps the field 1-Lipschitz in physical space.
        let stretch = self.scale.min_element();
        let roundoff =
            32.0 * f64::EPSILON * ((low.abs().max(high.abs()) * self.scale).max_element() + reach);
        const BLOCK: i32 = 8;
        for y in (first.y..=last.y).step_by(BLOCK as usize) {
            for x in columns.clone().step_by(BLOCK as usize) {
                let end_x = (x + BLOCK - 1).min(*columns.end());
                let end_y = (y + BLOCK - 1).min(last.y);
                let start = self.node(x, y);
                let end = self.node(end_x, end_y);
                let middle = start.midpoint(end);
                let uncertainty = ((end - start) * self.scale).length() * 0.5 + roundoff;
                let removal = removable.signed_clearance(middle) * stretch;
                if removal + uncertainty <= clearance_margin {
                    continue;
                }
                let centre = component.signed_clearance(middle) * stretch;
                if centre + uncertainty < -reach {
                    continue;
                }
                for j in y..=end_y {
                    for i in x..=end_x {
                        if self.value(i, j) <= 0.0 {
                            continue;
                        }
                        let point = self.node(i, j);
                        if (removal - uncertainty > clearance_margin
                            || removable.signed_clearance(point) * stretch > clearance_margin)
                            && (centre - uncertainty >= -reach
                                || component.signed_clearance(point) * stretch >= -reach)
                        {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Remaining material estimate, including stock that a cutter may not reach.
    pub(super) fn residue_area(&self) -> f64 {
        self.positive_nodes as f64 * self.spacing.x * self.spacing.y * self.scale.x * self.scale.y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rectangle(x: [f64; 2], y: [f64; 2]) -> Region2 {
        Region2::rectangle(Point2::new(x[0], y[0]), Point2::new(x[1], y[1])).unwrap()
    }

    #[test]
    fn remnant_search_keeps_reachable_stock_outside_the_allowance() {
        let incoming = rectangle([-8.0, 8.0], [-8.0, 8.0]);
        let outside_reach = rectangle([4.0, 8.0], [-8.0, 8.0]);
        let inside_reach = rectangle([2.0, 8.0], [-8.0, 8.0]);
        let raster = Raster::new(&incoming, &incoming, 1.0, 0.3, PI / 4.0, true, 0.05).unwrap();
        assert!(!raster.may_cut_remnant(Point2::ZERO, &outside_reach, 0.05));
        assert!(raster.may_cut_remnant(Point2::ZERO, &inside_reach, 0.05));
    }

    #[test]
    fn local_raster_includes_the_whole_cutter_footprint() {
        let stock = rectangle([-100.0, 100.0], [-100.0, 100.0]);
        let domain = rectangle([-1.0, 1.0], [-1.0, 1.0]);
        let radius = 2.0;
        let mut raster = Raster::new_local(&stock, &domain, radius, 0.5, 0.8, true, 0.01).unwrap();
        let from = Point2::new(-0.9, -0.8);
        let to = Point2::new(0.9, 0.8);
        assert!(raster.legal(from, to));
        assert!(raster.engagement(from, to).unwrap().to_degrees() > 179.0);
        raster.stamp(from, to);
        let outside_domain = to + Point2::X * (radius - 0.01);
        assert!(raster.material(outside_domain, true) <= 0.0);
        assert!(raster.material(to + Point2::X * (radius + 0.01), true) > 0.0);
    }

    #[test]
    fn forward_arc_matches_half_plane_and_rejects_recovery_slot() {
        let radius = 4.0;
        let angle = 45_f64.to_radians();
        let stock = rectangle([-20.0, 20.0], [-20.0, 0.0]);
        let centre_domain = rectangle([-25.0, 25.0], [-25.0, 10.0]);
        let mut raster =
            Raster::new(&stock, &centre_domain, radius, 2.0, angle, true, 0.01).unwrap();
        let start = Point2::new(-5.0, radius * angle.cos());
        let end = Point2::new(5.0, start.y);
        let measured = raster.engagement(start, end).unwrap();
        assert!((measured - angle).abs().to_degrees() < 0.05, "{measured}");

        let centre = Point2::new(0.0, -10.0);
        assert!(raster.material(centre, true) > 0.0);
        assert!(raster.stamp(centre, centre) > 0);
        assert!(raster.material(centre, true) <= 0.0);
        let fault = centre + Point2::X * (radius / 12.0);
        assert!(raster.engagement(centre, fault).unwrap().to_degrees() > 178.0);
        assert!(raster.step(centre, None, true).is_none());
    }

    #[test]
    fn tiled_sweeps_preserve_material_sign_and_boundary_distance() {
        let stock = rectangle([-10.0, 10.0], [-10.0, 10.0]);
        let domain = rectangle([-12.0, 12.0], [-12.0, 12.0]);
        let radius = 2.0;
        let mut raster = Raster::new(&stock, &domain, radius, 0.5, 0.8, true, 0.01).unwrap();
        let tracks = [0.0, 8.5];
        for y in tracks {
            for k in 0..160 {
                let x = f64::from(k) * 0.1 - 8.0;
                raster.stamp(Point2::new(x, y), Point2::new(x + 0.1, y));
            }
        }
        assert!(raster.bins.iter().any(|tile| tile.sweeps.len() > 1));

        let mut certified = 0;
        for iy in -101..=101 {
            for ix in -101..=101 {
                let point = Point2::new(f64::from(ix) * 0.1, f64::from(iy) * 0.1);
                let dx = (point.x.abs() - 8.0).max(0.0);
                let incoming = stock.signed_clearance(point);
                let expected = if incoming <= 0.0 {
                    incoming
                } else {
                    tracks
                        .iter()
                        .map(|&y| dx.hypot(point.y - y) - radius)
                        .fold(incoming, f64::min)
                };
                let measured = raster.exact_material(point);
                assert_eq!(
                    raster.material_present(point),
                    raster.refine_material(point, 0.0, raster.min_length) > 0.0,
                    "{point:?}",
                );
                assert_eq!(measured > 1e-9, expected > 1e-9, "{point:?}");
                if let (_, Some(sign)) = raster.sample_with_sign::<true>(point) {
                    assert_eq!(sign > 0.0, measured > 0.0, "{point:?}");
                    certified += 1;
                }
                if expected.abs() < raster.pitch {
                    assert!(
                        (measured - expected).abs() < 1e-9,
                        "{point:?}: measured {measured}, expected {expected}",
                    );
                }
            }
        }
        assert!(certified > 0);
    }

    #[test]
    fn centre_chord_requires_more_than_legal_endpoints() {
        let stock = rectangle([-10.0, 10.0], [-10.0, 10.0]);
        let hole = Region2::circle(Point2::ZERO, 1.0).unwrap();
        let centre_domain = stock
            .boolean(
                &hole,
                chipwise_geom::plane2d::BooleanOp::Difference,
                chipwise_geom::plane2d::OffsetOptions {
                    tolerance_mm: 0.001,
                },
            )
            .unwrap()
            .region;
        let raster = Raster::new(&stock, &centre_domain, 1.0, 0.2, 1.0, true, 0.01).unwrap();
        let a = Point2::new(-2.0, 0.0);
        let b = Point2::new(2.0, 0.0);
        assert!(raster.legal(a, a));
        assert!(raster.legal(b, b));
        assert!(!raster.legal(a, b));
        assert!(raster.legal(a + 1.01 * Point2::Y, b + 1.01 * Point2::Y));
    }

    #[test]
    fn thin_material_between_nodes_prevents_a_stay_down_link() {
        let stock = rectangle([-10.0, 10.0], [0.012, 0.014]);
        let centre_domain = rectangle([-11.0, 11.0], [-3.0, 3.0]);
        let mut raster = Raster::new(&stock, &centre_domain, 2.0, 0.3, 0.8, true, 0.01).unwrap();
        let a = Point2::new(-0.2, 0.2);
        let b = Point2::new(0.2, 0.2);
        assert_eq!(raster.residue_area(), 0.0);
        assert!(!raster.swept_clear(a, b));
        raster.stamp(a, b);
        assert!(raster.swept_clear(b, a));
    }

    #[test]
    fn can_step_from_enclosed_annular_helix() {
        let stock = Region2::circle(Point2::ZERO, 10.0).unwrap();
        let inner = Region2::circle(Point2::ZERO, 4.1).unwrap();
        let outer = Region2::circle(Point2::ZERO, 5.8).unwrap();
        let annulus = outer
            .boolean(
                &inner,
                chipwise_geom::plane2d::BooleanOp::Difference,
                chipwise_geom::plane2d::OffsetOptions {
                    tolerance_mm: 0.001,
                },
            )
            .unwrap()
            .region;
        let radius = 1.5;
        let mut raster = Raster::new(
            &stock,
            &annulus,
            radius,
            0.9,
            70_f64.to_radians(),
            true,
            0.05,
        )
        .unwrap();
        let centre = Point2::new(-1.365, -4.778);
        let track: Vec<_> = (0..=48)
            .map(|i| {
                let angle = i as f64 * PI / 24.0;
                centre + 0.70 * Vec2::new(angle.cos(), -angle.sin())
            })
            .collect();
        for chord in track.windows(2) {
            raster.stamp(chord[0], chord[1]);
        }
        let (mut from, mut to) = raster
            .next_start(track.iter().copied(), false)
            .expect("steering can leave a cleared entry ring without slotting");
        let mut cuts = 0;
        for _ in 0..128 {
            raster.stamp(from, to);
            cuts += 1;
            let Some(next) = raster.step(to, Some(from), false) else {
                break;
            };
            from = to;
            to = next;
        }
        assert!(cuts >= 5, "{cuts} cuts stopped at {to:?}");
    }

    #[test]
    fn steering_rejects_tight_radius() {
        let stock = rectangle([-10.0, 10.0], [-10.0, 0.0]);
        let centre_domain = rectangle([-11.0, 11.0], [-11.0, 3.0]);
        let mut raster = Raster::new(&stock, &centre_domain, 2.0, 0.3, 0.6, true, 0.01).unwrap();
        let start = Point2::ZERO;
        let right_turn = |raster: &Raster<'_>, length| {
            let prior = Vec2::new(length, 0.0);
            raster.candidate(start, Some(prior), FRAC_PI_2, FRAC_PI_2, length, 0.6)
        };
        assert!(right_turn(&raster, 0.1).is_none());
        assert!(right_turn(&raster, 1.8).is_some());
        raster.set_open_component(true);
        assert!(right_turn(&raster, 1.8).is_none());
    }

    #[test]
    fn residue_search_respects_component_and_allowance_margin() {
        let stock = rectangle([-10.0, 10.0], [-10.0, 10.0]);
        let left = rectangle([-8.0, -6.0], [-1.0, 1.0]);
        let right = rectangle([6.0, 8.0], [-1.0, 1.0]);
        let mut raster = Raster::new(&stock, &left, 2.0, 0.3, 0.8, true, 0.01).unwrap();
        assert!(!raster.has_reachable_residue(&right, &left, 0.1));
        assert!(raster.has_reachable_residue(&left, &left, 0.1));
        let at = Point2::new(-7.0, 0.0);
        raster.stamp(at, at);
        assert!(!raster.has_reachable_residue(&left, &left, 0.1));
        assert!(raster.residue_area() > 0.0);
    }

    struct PeriodicBand {
        material_top: f64,
        stretch: f64,
    }

    impl SectionGeometry for PeriodicBand {
        fn bounds(&self) -> Aabb2 {
            Aabb2 {
                min: Point2::new(-10.0, 0.0),
                max: Point2::new(10.0, 20.0),
            }
        }

        fn stock_clearance(&self, at: Point2) -> f64 {
            let y = (at.y - self.material_top + 15.0).rem_euclid(20.0) - 10.0;
            (5.0 - y.abs()).min(10.0 - at.x.abs()) * self.stretch.min(1.0)
        }

        fn centre_clearance(&self, at: Point2) -> f64 {
            10.0 - at.x.abs()
        }

        fn period(&self) -> Option<f64> {
            Some(20.0)
        }

        fn stretch(&self) -> Vec2 {
            Vec2::new(1.0, self.stretch)
        }
    }

    #[test]
    fn scaled_footprint_wraps_and_has_stable_fractional_phase() {
        let radius = 2.0;
        let angle = 60_f64.to_radians();
        let stretch = 1.25;
        let start = Point2::new(-2.0, 0.0);
        let end = Point2::new(2.0, 0.0);
        let mut measurements = Vec::new();
        for top in [-0.13, -0.10, -0.07, -0.04] {
            let mut raster = Raster::from_section(
                PeriodicBand {
                    material_top: top,
                    stretch,
                },
                radius,
                1.0,
                angle,
                true,
                0.01,
            )
            .unwrap();
            let y = top + radius * angle.cos() / stretch;
            let offset = y * Point2::Y;
            let measured = raster.engagement(start + offset, end + offset).unwrap();
            assert!((measured - angle).abs().to_degrees() < 0.1, "{measured}");
            measurements.push(measured);
            assert!(raster.legal(Point2::new(0.0, -0.2), Point2::new(0.0, 0.2)));
            assert!(raster.stamp(Point2::new(0.0, -0.2), Point2::new(0.0, 0.2)) > 0);
            assert!(raster.material(Point2::new(0.0, 19.5), true) <= 0.0);
        }
        let spread = measurements
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max)
            - measurements.iter().copied().fold(f64::INFINITY, f64::min);
        assert!(spread.to_degrees() < 5.0, "{spread}");
    }

    // Sample circle points at a different resolution against the analytic
    // half-plane and all accepted prior chords. No planner cells or load
    // estimates are used by this replay.
    fn replay_steering(points: &[Point2], material_top: f64, radius: f64) -> Vec<f64> {
        let mut measurements = Vec::new();
        for (i, pair) in points.windows(2).enumerate().skip(1) {
            let heading = (pair[1] - pair[0]).normalize();
            let perp = heading.perp();
            for j in 0..8 {
                let centre = pair[0].lerp(pair[1], (j as f64 + 0.5) / 8.0);
                let mut occupied = 0;
                for k in 0..720 {
                    let angle = -FRAC_PI_2 + PI * (k as f64 + 0.5) / 720.0;
                    let q = centre + radius * (heading * angle.cos() + perp * angle.sin());
                    if q.y >= material_top {
                        continue;
                    }
                    let material = points[..=i].windows(2).all(|prior| {
                        let v = prior[1] - prior[0];
                        let fraction = ((q - prior[0]).dot(v) / v.length_squared()).clamp(0.0, 1.0);
                        q.distance_squared(prior[0] + fraction * v) > radius * radius
                    });
                    occupied += usize::from(material);
                }
                measurements.push(occupied as f64 * 180.0 / 720.0);
            }
        }
        measurements.sort_by(f64::total_cmp);
        measurements
    }

    #[test]
    fn steered_chords_replay_under_cap_at_fractional_phases() {
        let radius = 2.0;
        let target = 60_f64.to_radians();
        let mut p95: Vec<f64> = Vec::new();
        for top in [-0.13, -0.10, -0.07, -0.04] {
            let mut raster = Raster::from_section(
                PeriodicBand {
                    material_top: top,
                    stretch: 1.0,
                },
                radius,
                1.0,
                target,
                true,
                0.01,
            )
            .unwrap();
            let at = Point2::new(-4.0, top + radius * target.cos());
            let previous = at - 0.25 * Point2::X;
            let mut points = vec![previous, at];
            raster.stamp(previous, at);
            for _ in 0..16 {
                let a = points[points.len() - 2];
                let b = points[points.len() - 1];
                let c = raster
                    .step(b, Some(a), false)
                    .expect("continue along the open band");
                raster.stamp(b, c);
                points.push(c);
            }
            let replay = replay_steering(&points, top, radius);
            let peak = replay[replay.len() - 1];
            assert!(peak <= target.to_degrees() * 1.10, "{peak:.2}°");
            p95.push(replay[(replay.len() as f64 * 0.95).ceil() as usize - 1]);
        }
        p95.sort_by(f64::total_cmp);
        assert!(p95.last().unwrap() - p95[0] <= 5.0, "{p95:?}");
    }
}

/// xplat diagnostic (side branch only): with CHIPWISE_XPLAT_NEAR="x,y,r",
/// steps starting within r of (x, y) print their search as f64 bit patterns.
mod xplat {
    use super::Point2;
    use std::sync::OnceLock;

    fn filter() -> Option<(f64, f64, f64)> {
        static FILTER: OnceLock<Option<(f64, f64, f64)>> = OnceLock::new();
        *FILTER.get_or_init(|| {
            let text = std::env::var("CHIPWISE_XPLAT_NEAR").ok()?;
            let v: Vec<f64> = text.split(',').filter_map(|s| s.trim().parse().ok()).collect();
            (v.len() == 3).then(|| (v[0], v[1], v[2]))
        })
    }

    pub(super) fn near(p: Point2) -> bool {
        filter().is_some_and(|(x, y, r)| (p.x - x).hypot(p.y - y) <= r)
    }

    pub(super) fn point(p: Point2) -> String {
        format!("({:.6},{:.6} | {:016x},{:016x})", p.x, p.y, p.x.to_bits(), p.y.to_bits())
    }
}
