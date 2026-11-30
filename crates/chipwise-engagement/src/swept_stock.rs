//! Remaining material in columns through a stock solid after cutting sweeps.
//! Lengths are millimetres. A feed sweeps the finite cutting envelope from
//! its initial pose through its final pose. A rapid or dwell removes nothing.

use crate::geometry::GeometryCatalog;
use crate::{Bounds, Move, Shape, Tool};
use std::collections::{HashMap, HashSet};

/// Nose height of a built-in cutter above its tip at radial distance `r`,
/// before flute clipping. Registered and unsupported cutters return infinity.
pub fn height_at_radius(tool: Tool, r: f64) -> f64 {
    if !(0.0..=tool.radius).contains(&r) {
        return f64::INFINITY;
    }
    let corner = match tool.shape {
        Shape::Flat => return 0.0,
        Shape::Cone { slope, tip_radius } => return (r - tip_radius).max(0.0) * slope,
        Shape::Bull { corner_radius } => corner_radius,
        Shape::Ball => tool.radius,
        Shape::Unsupported | Shape::Registered(_) => return f64::INFINITY,
    };
    let d = (r - (tool.radius - corner)).clamp(0.0, corner);
    // Rationalized circular sag preserves shallow ball/bull scallops.
    d * d / (corner + ((corner - d) * (corner + d)).sqrt())
}

/// Radius of a built-in cutting envelope at height `h` along the tool axis.
/// Registered and unsupported cutters have no built-in envelope and return zero.
pub fn radius_at_height(tool: Tool, h: f64) -> f64 {
    if !(0.0..=tool.flute_length).contains(&h) {
        return 0.0;
    }
    let corner = match tool.shape {
        Shape::Flat => return tool.radius,
        Shape::Cone { slope, tip_radius } => return (tip_radius + h / slope).min(tool.radius),
        Shape::Bull { corner_radius } => corner_radius,
        Shape::Ball => tool.radius,
        Shape::Unsupported | Shape::Registered(_) => return 0.0,
    };
    if h < corner {
        tool.radius - corner + (h * (2.0 * corner - h)).sqrt()
    } else {
        tool.radius
    }
}

/// Supply an initial solid by returning its sorted disjoint material
/// intervals at each queried XY, clipped to the requested world-Z window.
/// Supports stock with holes, multiple solid layers and arbitrary outer faces.
pub trait StockColumns {
    fn bounds(&self) -> Bounds;
    fn intervals_into(&self, x: f64, y: f64, low: f64, high: f64, out: &mut Vec<[f64; 2]>);
}

/// A union of axis-aligned stock boxes, including disjoint or overlapping ones.
pub struct BoxStock {
    boxes: Vec<Bounds>,
    bounds: Bounds,
}

impl BoxStock {
    pub fn new(mut boxes: Vec<Bounds>) -> Self {
        boxes.sort_by(|a, b| a.min[2].total_cmp(&b.min[2]));
        let mut bounds = Bounds {
            min: [f64::INFINITY; 3],
            max: [f64::NEG_INFINITY; 3],
        };
        for b in &boxes {
            for axis in 0..3 {
                bounds.min[axis] = bounds.min[axis].min(b.min[axis]);
                bounds.max[axis] = bounds.max[axis].max(b.max[axis]);
            }
        }
        Self { boxes, bounds }
    }
}

impl StockColumns for BoxStock {
    fn bounds(&self) -> Bounds {
        self.bounds
    }

    fn intervals_into(&self, x: f64, y: f64, low: f64, high: f64, out: &mut Vec<[f64; 2]>) {
        out.clear();
        for b in &self.boxes {
            if x < b.min[0] || x > b.max[0] || y < b.min[1] || y > b.max[1] {
                continue;
            }
            let lo = low.max(b.min[2]);
            let hi = high.min(b.max[2]);
            if lo >= hi {
                continue;
            }
            if let Some(prior) = out.last_mut() {
                if lo <= prior[1] {
                    prior[1] = hi.max(prior[1]);
                    continue;
                }
            }
            out.push([lo, hi]);
        }
    }
}

struct Sweep {
    motion: Move,
    tool: Tool,
    bounds: Bounds,
    radius: f64,
    length: f64,
    ux: f64,
    uy: f64,
    dz: f64,
}

impl Sweep {
    fn new(m: Move, tool: Tool) -> Self {
        let dx = m.to[0] - m.from[0];
        let dy = m.to[1] - m.from[1];
        let length = dx.hypot(dy);
        let radius = match tool.shape {
            Shape::Unsupported | Shape::Registered(_) => tool.radius,
            _ => radius_at_height(tool, tool.flute_length),
        };
        let low_z = if m.dir < 0 { tool.flute_length } else { 0.0 };
        let high_z = if m.dir > 0 { tool.flute_length } else { 0.0 };
        let bounds = Bounds {
            min: [
                m.from[0].min(m.to[0]) - radius,
                m.from[1].min(m.to[1]) - radius,
                m.from[2].min(m.to[2]) - low_z,
            ],
            max: [
                m.from[0].max(m.to[0]) + radius,
                m.from[1].max(m.to[1]) + radius,
                m.from[2].max(m.to[2]) + high_z,
            ],
        };
        Self {
            motion: m,
            tool,
            bounds,
            radius,
            length,
            ux: if length > 0.0 { dx / length } else { 0.0 },
            uy: if length > 0.0 { dy / length } else { 0.0 },
            dz: (m.to[2] - m.from[2]) * f64::from(m.dir),
        }
    }

    fn remove(
        &self,
        x: f64,
        y: f64,
        fraction: f64,
        out: &mut Vec<[f64; 2]>,
        geometries: &GeometryCatalog,
        removed: &mut Vec<[f64; 2]>,
    ) -> Result<(), &'static str> {
        let b = &self.bounds;
        if out.is_empty()
            || x < b.min[0]
            || x > b.max[0]
            || y < b.min[1]
            || y > b.max[1]
            || b.max[2] <= out[0][0]
            || b.min[2] >= out[out.len() - 1][1]
        {
            return Ok(());
        }
        if let Shape::Registered(id) = self.tool.shape {
            // Missing providers are recorded as unknown when building the index.
            if let Some(geometry) = geometries.get(id) {
                removed.clear();
                geometry.swept_column(&self.motion, fraction, x, y, removed);
                if !removed.is_empty() {
                    let envelope = self.cylinder_column(x, y, fraction);
                    for &[low, high] in removed.iter() {
                        if !low.is_finite() || !high.is_finite() || low > high {
                            return Err(
                                "geometry returned a non-finite or reversed swept interval",
                            );
                        }
                        if low == high {
                            continue;
                        }
                        let Some([bottom, top]) = envelope else {
                            return Err("geometry removed material outside its swept radius");
                        };
                        let scale = bottom
                            .abs()
                            .max(top.abs())
                            .max(self.tool.flute_length)
                            .max(self.motion.from[2].abs())
                            .max(self.motion.to[2].abs());
                        let slack = 32.0 * f64::EPSILON * scale;
                        if low < bottom - slack || high > top + slack {
                            return Err("geometry removed material outside its swept axial extent");
                        }
                        subtract_interval(out, low.max(bottom), high.min(top));
                    }
                }
            }
            return Ok(());
        }
        // Every built-in swept body has a connected vertical slice at fixed XY.
        let [sx, sy, sz] = self.motion.from;
        let px = x - sx;
        let py = y - sy;
        let r = self.radius;
        let (nose, flute) = if self.length == 0.0 {
            let rho = px.hypot(py);
            if rho > r {
                return Ok(());
            }
            let z = fraction * self.dz;
            (
                z.min(0.0) + height_at_radius(self.tool, rho),
                z.max(0.0) + self.tool.flute_length,
            )
        } else {
            // Along-track distance u is measured from the closest point on
            // the infinite centreline. w is its perpendicular distance.
            let along = px * self.ux + py * self.uy;
            let w = (px * self.uy - py * self.ux).abs();
            if w > r {
                return Ok(());
            }
            let half = ((r - w) * (r + w)).sqrt();
            let lo = (-along).max(-half);
            let hi = (self.length * fraction - along).min(half);
            if lo > hi {
                return Ok(());
            }
            let slope = self.dz / self.length;
            let u = lowest_u(self.tool, w, slope, lo, hi);
            let rho = r.min(w.hypot(u));
            (
                slope * (along + u) + height_at_radius(self.tool, rho),
                slope * (along + if self.dz < 0.0 { lo } else { hi }) + self.tool.flute_length,
            )
        };
        let (low, high) = if self.motion.dir > 0 {
            (sz + nose, sz + flute)
        } else {
            (sz - flute, sz - nose)
        };
        subtract_interval(out, low, high);
        Ok(())
    }

    /// World-Z section of the declared bounding cylinder swept along this prefix.
    /// At fixed XY the cylinder only covers a particular interval of tip positions.
    fn cylinder_column(&self, x: f64, y: f64, fraction: f64) -> Option<[f64; 2]> {
        let [sx, sy, sz] = self.motion.from;
        let (px, py) = (x - sx, y - sy);
        let (entry, exit) = if self.length > 0.0 {
            let along = px * self.ux + py * self.uy;
            let across = (px * self.uy - py * self.ux).abs();
            let slack =
                32.0 * f64::EPSILON * self.radius.max(px.abs()).max(py.abs()).max(self.length);
            if across > self.radius + slack {
                return None;
            }
            let half = ((self.radius - across).max(0.0) * (self.radius + across)).sqrt();
            let start = (along - half).max(0.0);
            let end = (along + half).min(self.length * fraction);
            if start > end + slack {
                return None;
            }
            (
                (start / self.length).clamp(0.0, fraction),
                (end / self.length).clamp(0.0, fraction),
            )
        } else {
            let distance = px.hypot(py);
            if distance > self.radius * (1.0 + 32.0 * f64::EPSILON) {
                return None;
            }
            (0.0, fraction)
        };
        let delta = self.motion.to[2] - sz;
        let a = sz + delta * entry;
        let b = sz + delta * exit;
        let low = a.min(b);
        let high = a.max(b);
        Some(if self.motion.dir > 0 {
            [low, high + self.tool.flute_length]
        } else {
            [low - self.tool.flute_length, high]
        })
    }
}

fn subtract_interval(out: &mut Vec<[f64; 2]>, low: f64, high: f64) {
    if !(low < high) {
        return;
    }
    for i in (0..out.len()).rev() {
        let [a, b] = out[i];
        if low >= b {
            break;
        }
        if high <= a {
            continue;
        }
        if low > a {
            if high < b {
                out.insert(i + 1, [high, b]);
            }
            out[i][1] = low;
        } else if high < b {
            out[i][0] = high;
        } else {
            out.remove(i);
        }
    }
}

// Minimise the convex sum of linear Z and cutter sag. Flat, ball and cone
// noses have closed-form minima. The bull fillet has a monotone derivative.
fn lowest_u(tool: Tool, w: f64, slope: f64, mut lo: f64, mut hi: f64) -> f64 {
    if slope == 0.0 {
        return 0.0_f64.clamp(lo, hi);
    }
    let u = match tool.shape {
        Shape::Flat => return if slope < 0.0 { hi } else { lo },
        Shape::Ball => {
            -slope / slope.hypot(1.0) * ((tool.radius - w) * (tool.radius + w)).max(0.0).sqrt()
        }
        Shape::Cone {
            slope: taper,
            tip_radius,
        } => {
            if slope.abs() >= taper {
                return if slope < 0.0 { hi } else { lo };
            }
            let u = -slope * w / ((taper - slope) * (taper + slope)).sqrt();
            let land = ((tip_radius - w) * (tip_radius + w)).max(0.0).sqrt();
            -slope.signum() * u.abs().max(land)
        }
        Shape::Bull { corner_radius } => {
            if lo >= 0.0 && slope > 0.0 {
                return lo;
            }
            if hi <= 0.0 && slope < 0.0 {
                return hi;
            }
            let land = tool.radius - corner_radius;
            // 48 bisections bound coordinate error to the interval / 2^48.
            for _ in 0..48 {
                let mid = (lo + hi) / 2.0;
                let rho = w.hypot(mid);
                let d = (rho - land).max(0.0);
                let axial = ((corner_radius - d) * (corner_radius + d)).max(0.0).sqrt();
                let sign = if d == 0.0 {
                    slope
                } else {
                    slope * axial + d * mid / rho
                };
                if sign < 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            return (lo + hi) / 2.0;
        }
        Shape::Unsupported | Shape::Registered(_) => {
            unreachable!("only built-in noses use this minimizer")
        }
    };
    u.clamp(lo, hi)
}

fn intersects(a: Bounds, b: Bounds) -> bool {
    (0..3).all(|d| a.min[d] <= b.max[d] && a.max[d] >= b.min[d])
}

// Broad sweeps spanning many tiles stay in a separate list to bound index
// growth even for unusually long paths or large-diameter tools.
const PITCH: f64 = 12.0;
const TILES_PER_SWEEP: usize = 16_384;
const INDEX_ENTRIES: usize = 500_000;
fn tile(v: f64) -> i64 {
    (v / PITCH).floor() as i64
}

// IEEE +0 and -0 compare equal as geometric coordinates. Every other finite
// f64 uses its exact bits, so a one-ULP depth change is a different sweep.
fn coordinate_key(value: f64) -> u64 {
    if value == 0.0 { 0 } else { value.to_bits() }
}

#[derive(Eq, PartialEq, Hash)]
enum Envelope {
    Flat,
    Ball,
    Bull(u64),
    Cone(u64, u64),
    Registered(usize),
}

impl Envelope {
    fn of(shape: Shape) -> Option<Self> {
        Some(match shape {
            Shape::Flat => Self::Flat,
            Shape::Ball => Self::Ball,
            Shape::Bull { corner_radius } => Self::Bull(coordinate_key(corner_radius)),
            Shape::Cone { slope, tip_radius } => {
                Self::Cone(coordinate_key(slope), coordinate_key(tip_radius))
            }
            Shape::Registered(id) => Self::Registered(id),
            Shape::Unsupported => return None,
        })
    }
}

/// Arbitrary-time stock queries. Build once for an immutable program and
/// query times in any order. Unknown cutters conservatively leave material.
pub struct SweptStock<S = BoxStock> {
    moves: Vec<Move>,
    source: S,
    geometries: GeometryCatalog,
    sweeps: Vec<Option<Sweep>>,
    already_cleared: Vec<bool>,
    tiles: HashMap<(i64, i64), Vec<usize>>,
    broad: Vec<usize>,
    entries: usize,
    unknown: Vec<(usize, Option<Bounds>)>,
}

impl SweptStock<BoxStock> {
    pub fn new(boxes: Vec<Bounds>, moves: Vec<Move>) -> Self {
        Self::from_columns(BoxStock::new(boxes), moves)
    }
}

impl<S: StockColumns> SweptStock<S> {
    pub fn moves(&self) -> &[Move] {
        &self.moves
    }

    pub fn bounds(&self) -> Bounds {
        self.source.bounds()
    }

    pub fn geometries(&self) -> &GeometryCatalog {
        &self.geometries
    }

    pub fn from_columns(source: S, moves: Vec<Move>) -> Self {
        Self::with_geometries(source, moves, GeometryCatalog::default())
    }

    /// Bind registered shapes to immutable providers for this program. Tool
    /// radius and flute length must bound the provider's cutting envelope.
    pub fn with_geometries(source: S, moves: Vec<Move>, geometries: GeometryCatalog) -> Self {
        let mut stock = Self {
            geometries,
            sweeps: Vec::with_capacity(moves.len()),
            already_cleared: vec![false; moves.len()],
            source,
            moves,
            tiles: HashMap::new(),
            broad: Vec::new(),
            entries: 0,
            unknown: Vec::new(),
        };
        let mut envelopes = HashMap::new();
        let mut seen_chords = HashSet::new();
        for i in 0..stock.moves.len() {
            let motion = stock.moves[i];
            let sweep = if motion.rapid || motion.from == motion.to {
                None
            } else {
                match motion.tool {
                    None => {
                        stock.unknown.push((i, None));
                        None
                    }
                    Some(tool) => {
                        let sweep = Sweep::new(motion, tool);
                        let unknown = match tool.shape {
                            Shape::Unsupported => true,
                            Shape::Registered(id) => stock
                                .geometries
                                .get(id)
                                .is_none_or(|g| g.dimensions() != (tool.radius, tool.flute_length)),
                            _ => false,
                        };
                        if unknown {
                            let bounded = tool.radius.is_finite()
                                && tool.radius > 0.0
                                && tool.flute_length.is_finite()
                                && tool.flute_length > 0.0;
                            // A mutated handle can understate the registered dimensions.
                            // In that case neither bound alone describes the unknown sweep.
                            let mut bounds = bounded.then_some(sweep.bounds);
                            if let Shape::Registered(id) = tool.shape
                                && let Some(provider) = stock.geometries.get(id)
                            {
                                let (r, h) = provider.dimensions();
                                bounds = bounds
                                    .filter(|_| {
                                        r.is_finite() && r > 0.0 && h.is_finite() && h > 0.0
                                    })
                                    .map(|_| {
                                        Sweep::new(
                                            motion,
                                            Tool {
                                                radius: r.max(tool.radius),
                                                flute_length: h.max(tool.flute_length),
                                                ..tool
                                            },
                                        )
                                        .bounds
                                    });
                            }
                            stock.unknown.push((i, bounds));
                            None
                        } else {
                            if let Some(shape) = Envelope::of(tool.shape) {
                                let key = (
                                    shape,
                                    coordinate_key(tool.radius),
                                    coordinate_key(tool.flute_length),
                                    motion.dir,
                                );
                                let next_id = envelopes.len();
                                let envelope = *envelopes.entry(key).or_insert(next_id);
                                let a = motion.from.map(coordinate_key);
                                let b = motion.to.map(coordinate_key);
                                stock.already_cleared[i] =
                                    !seen_chords.insert((envelope, a.min(b), a.max(b)));
                            }
                            stock.index(i, &sweep);
                            Some(sweep)
                        }
                    }
                }
            };
            stock.sweeps.push(sweep);
        }
        stock
    }

    fn index(&mut self, i: usize, s: &Sweep) {
        let bounds = self.source.bounds();
        if !intersects(s.bounds, bounds) {
            return;
        }
        let x0 = s.bounds.min[0].max(bounds.min[0]);
        let x1 = s.bounds.max[0].min(bounds.max[0]);
        let y0 = s.bounds.min[1].max(bounds.min[1]);
        let y1 = s.bounds.max[1].min(bounds.max[1]);
        let tile_budget = (INDEX_ENTRIES - self.entries).min(TILES_PER_SWEEP);
        let footprint = (2.0 + (x1 - x0) / PITCH) * (2.0 + (y1 - y0) / PITCH);
        if footprint > tile_budget as f64 {
            self.broad.push(i);
            return;
        }
        let [sx, sy, _] = s.motion.from;
        let dx = s.motion.to[0] - sx;
        let dy = s.motion.to[1] - sy;
        for iy in tile(y0)..=tile(y1) {
            // Restrict diagonals to their swept strip within the tile row.
            let (low, high) = if dy == 0.0 {
                (x0, x1)
            } else {
                let a = ((iy as f64 * PITCH - s.radius - sy) / dy).clamp(0.0, 1.0);
                let b = (((iy as f64 + 1.0) * PITCH + s.radius - sy) / dy).clamp(0.0, 1.0);
                let xa = sx + dx * a;
                let xb = sx + dx * b;
                (x0.max(xa.min(xb) - s.radius), x1.min(xa.max(xb) + s.radius))
            };
            for ix in tile(low)..=tile(high) {
                self.tiles.entry((ix, iy)).or_default().push(i);
                self.entries += 1;
            }
        }
    }

    /// True if an earlier completed cutting chord swept this exact envelope
    /// between the same endpoints, in either order. Every pose on the current
    /// chord is then contained in a previously removed volume. Subsequent
    /// moves can only remove more material. Partial and near matches are left
    /// to geometric evaluation. Rapids and dwells never establish this proof.
    pub fn already_cleared(&self, index: usize) -> bool {
        self.already_cleared.get(index).copied().unwrap_or(false)
    }

    /// Whether an unknown cutting envelope in [0,index) could have removed
    /// material in these bounds. Without cutter dimensions its reach is unknown.
    pub fn has_unknown_before(&self, index: usize, bounds: Bounds) -> bool {
        self.unknown
            .iter()
            .take_while(|(i, _)| *i < index)
            .any(|(_, envelope)| envelope.is_none_or(|b| intersects(b, bounds)))
    }

    pub fn intervals(
        &self,
        x: f64,
        y: f64,
        index: usize,
        fraction: f64,
        low: f64,
        high: f64,
    ) -> Vec<[f64; 2]> {
        let mut out = Vec::new();
        self.intervals_into(x, y, index, fraction, low, high, &mut out);
        out
    }

    /// Column after completed moves [0,index) and the requested fraction of
    /// move index. Pass index=moves.len(),fraction=0 for the finished stock.
    /// If a registered cutter outputs an invalid sweep, this compatibility
    /// method returns the uncut source column. Use `try_intervals_into` to
    /// distinguish that fallback from a column with no tool contact.
    pub fn intervals_into(
        &self,
        x: f64,
        y: f64,
        index: usize,
        fraction: f64,
        low: f64,
        high: f64,
        out: &mut Vec<[f64; 2]>,
    ) {
        let _ = self.try_intervals_into(x, y, index, fraction, low, high, out);
    }

    /// Compute remaining material, reporting invalid registered cutter intervals
    /// with the offending move index. On error, `out` contains initial stock
    /// in the requested column and window, with no partial subtraction.
    pub fn try_intervals_into(
        &self,
        x: f64,
        y: f64,
        index: usize,
        fraction: f64,
        low: f64,
        high: f64,
        out: &mut Vec<[f64; 2]>,
    ) -> Result<(), String> {
        out.clear();
        self.source.intervals_into(x, y, low, high, out);
        if out.is_empty() {
            return Ok(());
        }
        let end = index.saturating_add(usize::from(fraction > 0.0));
        let nearby = self
            .tiles
            .get(&(tile(x), tile(y)))
            .map_or(&[][..], Vec::as_slice);
        let mut removed = Vec::new();
        for list in [nearby, self.broad.as_slice()] {
            let count = list.partition_point(|&i| i < end);
            for &i in list[..count].iter().rev() {
                let s = self.sweeps[i]
                    .as_ref()
                    .expect("only known cutting sweeps are indexed");
                if let Err(reason) = s.remove(
                    x,
                    y,
                    if i == index { fraction } else { 1.0 },
                    out,
                    &self.geometries,
                    &mut removed,
                ) {
                    out.clear();
                    self.source.intervals_into(x, y, low, high, out);
                    return Err(format!("move {i}: {reason}"));
                }
                if out.is_empty() {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: Bounds = Bounds {
        min: [-20., -20., -10.],
        max: [20., 20., 10.],
    };
    fn tool(shape: Shape, radius: f64, flute_length: f64) -> Tool {
        Tool {
            shape,
            radius,
            flute_length,
        }
    }
    fn chord(from: [f64; 3], to: [f64; 3], tool: Tool, dir: i8) -> Move {
        Move {
            from,
            to,
            tool: Some(tool),
            dir,
            rapid: false,
        }
    }
    fn near(actual: f64, expected: f64, tol: f64) {
        assert!(
            (actual - expected).abs() <= tol,
            "expected {expected} ± {tol}, got {actual}"
        );
    }

    #[test]
    fn reversed_segmented_xyz_path_is_already_clear_after_an_unknown_cut() {
        let cutter = tool(Shape::Ball, 2., 4.);
        let a = [-0.0, 0.2, -2.];
        let mid = [1.5, 1.7, -2.75];
        let end = [0.25, 2.0, -3.];
        let forward = chord(a, mid, cutter, 1);
        let unknown = Move {
            tool: None,
            ..forward
        };
        let reverse = chord(mid, [0., 0.2, -2.], cutter, 1);
        let stock = SweptStock::new(
            vec![BLOCK],
            vec![
                forward,
                chord(mid, end, cutter, 1),
                unknown,
                chord(end, mid, cutter, 1),
                reverse,
                forward,
                Move {
                    rapid: true,
                    ..reverse
                },
                Move { to: mid, ..reverse },
            ],
        );
        assert_eq!(
            (0..8).map(|i| stock.already_cleared(i)).collect::<Vec<_>>(),
            [false, false, false, true, true, true, false, false]
        );
    }

    #[test]
    fn proof_requires_same_cutter_axis_and_exact_coordinates() {
        let cutter = tool(
            Shape::Cone {
                slope: 1.,
                tip_radius: 0.,
            },
            2.,
            4.,
        );
        let first = chord([0., 0., -2.], [4., 0., -2.], cutter, 1);
        let deeper = (-2.0_f64).next_down();
        let repeat = chord(first.to, first.from, cutter, 1);
        let stock = SweptStock::new(
            vec![BLOCK],
            vec![
                Move {
                    rapid: true,
                    ..first
                },
                first,
                chord([4., 0., deeper], [0., 0., deeper], cutter, 1),
                Move { dir: -1, ..repeat },
                Move {
                    tool: Some(Tool {
                        radius: 2.1,
                        ..cutter
                    }),
                    ..repeat
                },
                Move {
                    tool: Some(Tool {
                        flute_length: 3.9,
                        ..cutter
                    }),
                    ..repeat
                },
                Move {
                    tool: Some(Tool {
                        shape: Shape::Cone {
                            slope: 1.,
                            tip_radius: 0.01,
                        },
                        ..cutter
                    }),
                    ..repeat
                },
                Move {
                    tool: Some(Tool {
                        shape: Shape::Bull { corner_radius: 0.5 },
                        ..cutter
                    }),
                    ..repeat
                },
                repeat,
            ],
        );
        assert!((0..8).all(|i| !stock.already_cleared(i)));
        assert!(stock.already_cleared(8));
        // On the cone's centerline, the nearby lowered pass actually removes
        // material between the two tips, however thin that layer is.
        assert_eq!(
            stock.intervals(2., 0., 2, 0., deeper, -2.),
            vec![[deeper, -2.]]
        );
        assert!(stock.intervals(2., 0., 3, 0., deeper, -2.).is_empty());
    }

    #[test]
    fn matching_provider_dimensions_do_not_establish_matching_sweeps() {
        use crate::geometry::{AxialBand, AxialBands};
        let mut catalog = GeometryCatalog::default();
        let mut cut = |bottom| {
            catalog
                .register(
                    AxialBands::new(vec![AxialBand {
                        bottom,
                        top: 4.,
                        radius: 2.,
                    }])
                    .unwrap(),
                )
                .unwrap()
        };
        let a = cut(0.);
        let b = cut(1.);
        let path = chord([0., 0., 0.], [2., 3., 1.], a, 1);
        let stock = SweptStock::with_geometries(
            BoxStock::new(vec![BLOCK]),
            vec![
                path,
                Move {
                    tool: Some(b),
                    ..path
                },
                chord(path.to, path.from, a, 1),
            ],
            catalog,
        );
        assert!(!stock.already_cleared(1));
        assert!(stock.already_cleared(2));
    }

    #[test]
    fn missing_registered_provider_leaves_stock_uncertain_within_its_envelope() {
        let cut = chord(
            [-4., 0., -3.],
            [4., 0., -2.],
            tool(Shape::Registered(42), 2., 3.),
            1,
        );
        let stock = SweptStock::new(vec![BLOCK], vec![cut]);
        assert!(stock.geometries().get(42).is_none());
        assert_eq!(stock.intervals(0., 0., 1, 0., -10., 10.), vec![[-10., 10.]]);
        assert!(stock.has_unknown_before(1, BLOCK));
        assert!(!stock.has_unknown_before(0, BLOCK));
        assert!(!stock.has_unknown_before(
            1,
            Bounds {
                min: [9.; 3],
                max: [10.; 3]
            }
        ));
    }

    struct ReportedSweep(Vec<[f64; 2]>);

    impl crate::geometry::CutterGeometry for ReportedSweep {
        fn dimensions(&self) -> (f64, f64) {
            (2.0, 2.0)
        }
        fn swept_column(&self, _: &Move, _: f64, _: f64, _: f64, out: &mut Vec<[f64; 2]>) {
            out.extend_from_slice(&self.0);
        }
        fn contact(
            &self,
            _: &mut dyn crate::geometry::ContactProbe,
            _: crate::geometry::SectorMotion,
        ) -> crate::geometry::SectorContact {
            Default::default()
        }
    }

    #[test]
    fn invalid_provider_output_rolls_back_the_entire_stock_query() {
        for interval in [
            [-0.5, f64::INFINITY],
            [f64::NAN, 0.5],
            [0.5, 0.0],
            [-1.01, -0.5],
        ] {
            let mut catalog = GeometryCatalog::default();
            // The valid first interval consumes the entire query window. The
            // invalid interval still invalidates the provider's answer.
            let bad = catalog
                .register(ReportedSweep(vec![[-1.0, 1.0], interval]))
                .unwrap();
            let cut = chord([-4., 0., -1.], [4., 0., -1.], bad, 1);
            let valid = chord([-4., 0., 0.], [4., 0., 0.], tool(Shape::Flat, 2., 1.), 1);
            let stock =
                SweptStock::with_geometries(BoxStock::new(vec![BLOCK]), vec![cut, valid], catalog);
            let mut out = Vec::new();
            let err = stock
                .try_intervals_into(0., 0., 2, 0., -0.75, 0.75, &mut out)
                .unwrap_err();
            assert!(err.contains("move 0"));
            assert_eq!(out, [[-0.75, 0.75]]);
            assert_eq!(stock.intervals(0., 0., 2, 0., -0.75, 0.75), out);
        }
    }

    #[test]
    fn provider_is_bounded_by_prefix_and_radius_at_this_column_in_either_setup() {
        for dir in [-1, 1] {
            let sign = f64::from(dir);
            let mut catalog = GeometryCatalog::default();
            // Fits within the full bounding box but requires the tip to be
            // farther along the ramp than it can be while covering this XY.
            let invalid = if dir > 0 { [0.25, 0.5] } else { [-0.5, -0.25] };
            let bad = catalog.register(ReportedSweep(vec![invalid])).unwrap();
            let cut = chord([-4., 0., -4. * sign], [4., 0., 4. * sign], bad, dir);
            let stock = SweptStock::with_geometries(BoxStock::new(vec![BLOCK]), vec![cut], catalog);
            let mut out = Vec::new();
            for (x, fraction, reason) in [
                (-4.0, 1.0, "axial"),
                (2.0, 0.1, "radius"),
                (-3.0, 0.05, "axial"),
            ] {
                let err = stock
                    .try_intervals_into(x, 0., 0, fraction, -9., 9., &mut out)
                    .unwrap_err();
                assert!(err.contains(reason), "{err}");
                assert_eq!(out, [[-9.0, 9.0]]);
            }
        }
    }

    #[test]
    fn rounds_provider_endpoints_to_the_envelope_and_ignores_empty_intervals() {
        let mut catalog = GeometryCatalog::default();
        let c = catalog
            .register(ReportedSweep(vec![
                [45.0, 45.0],
                [-1.0 - f64::EPSILON, 1.0 + f64::EPSILON],
            ]))
            .unwrap();
        let cut = chord([-4., 0., -1.], [4., 0., -1.], c, 1);
        let stock = SweptStock::with_geometries(BoxStock::new(vec![BLOCK]), vec![cut], catalog);
        let mut out = Vec::new();
        stock
            .try_intervals_into(0., 0., 1, 0., -2., 2., &mut out)
            .unwrap();
        assert_eq!(out, [[-2., -1.], [1., 2.]]);
    }

    #[test]
    fn mismatched_provider_handle_cannot_authorize_a_cut_with_an_incorrect_extent() {
        let mut catalog = GeometryCatalog::default();
        let c = catalog.register(ReportedSweep(vec![[-1., 1.]])).unwrap();
        let cut = chord(
            [-4., 0., -1.],
            [4., 0., -1.],
            Tool {
                radius: 0.25,
                flute_length: 0.5,
                ..c
            },
            1,
        );
        let stock = SweptStock::with_geometries(BoxStock::new(vec![BLOCK]), vec![cut], catalog);
        let outside_handle = Bounds {
            min: [0., 1.5, 0.5],
            max: [1., 1.75, 0.75],
        };
        assert!(stock.has_unknown_before(1, outside_handle));
        assert_eq!(stock.intervals(0., 0., 1, 0., -2., 2.), [[-2., 2.]]);
    }

    #[test]
    fn finite_flutes_leave_material_above_and_below() {
        let cutter = tool(Shape::Flat, 2., 1.);
        let top = chord([-5., 0., -2.], [5., 0., -2.], cutter, 1);
        let bottom = chord([5., 0., -4.], [-5., 0., -4.], cutter, -1);
        let stock = SweptStock::new(vec![BLOCK], vec![top, bottom]);
        let after = stock.intervals(0., 0., 2, 0., -10., 10.);
        assert_eq!(after, vec![[-10., -5.], [-4., -2.], [-1., 10.]]);
        assert_eq!(
            stock.intervals(0., 0., 0, 0.2, -10., 10.),
            vec![[-10., 10.]]
        );
        assert_eq!(
            stock.intervals(0., 0., 0, 0.4, -10., 10.),
            vec![[-10., -2.], [-1., 10.]]
        );
        assert_eq!(stock.intervals(0., 0., 1, 0., -1.5, 1.), vec![[-1., 1.]]);
    }

    #[test]
    fn union_of_boxes_merges_only_material_at_query_xy() {
        let b = |x: f64, z: f64, top: f64| Bounds {
            min: [x, -2., z],
            max: [3., 2., top],
        };
        let stock = SweptStock::new(vec![b(0., 1., 4.), b(-1., -3., 2.), b(-1., 5., 6.)], vec![]);
        assert_eq!(
            stock.intervals(1., 0., 0, 0., -9., 9.),
            vec![[-3., 4.], [5., 6.]]
        );
        assert_eq!(
            stock.intervals(-0.1, 0., 0, 0., -9., 9.),
            vec![[-3., 2.], [5., 6.]]
        );
        assert!(stock.intervals(4., 0., 0, 0., -9., 9.).is_empty());
    }

    #[test]
    fn shallow_pointed_cutters_use_the_radius_available_at_flute_end() {
        let cutters = [
            (tool(Shape::Ball, 3., 1.), 5_f64.sqrt()),
            (
                tool(
                    Shape::Cone {
                        slope: 2.,
                        tip_radius: 0.5,
                    },
                    3.,
                    2.,
                ),
                1.5,
            ),
            (tool(Shape::Bull { corner_radius: 1. }, 3., 0.4), 2.8),
        ];
        for (c, r) in cutters {
            near(radius_at_height(c, c.flute_length), r, 1e-12);
            near(height_at_radius(c, r), c.flute_length, 1e-12);
            let stock =
                SweptStock::new(vec![BLOCK], vec![chord([0., 0., 0.], [0., 0., -1.], c, 1)]);
            assert_eq!(
                stock.intervals(r + 0.01, 0., 1, 0., -10., 10.),
                vec![[-10., 10.]]
            );
            let col = stock.intervals(r - 0.1, 0., 1, 0., -10., 10.);
            assert_eq!(col.len(), 2);
            near(col[0][1], -1. + height_at_radius(c, r - 0.1), 1e-12);
            near(col[1][0], c.flute_length, 1e-12);
        }
    }

    #[test]
    fn ball_on_a_ramp_has_a_tilted_capsule_midsection() {
        let ball = tool(Shape::Ball, 3., 6.);
        let stock = SweptStock::new(
            vec![BLOCK],
            vec![chord([-10., 0., -3.], [10., 0., -1.], ball, 1)],
        );
        let col = stock.intervals(0., 1., 1, 0., -10., 10.);
        near(col[0][1], -2. + 3. - (8.0_f64 * 1.01).sqrt(), 1e-12);
        near(col[1][0], -2. + 0.1 * 8.0_f64.sqrt() + 6., 1e-12);
    }

    #[test]
    fn swept_nose_extrema_match_uniform_pose_oracle_and_chord_subdivision() {
        let shapes = [
            Shape::Flat,
            Shape::Ball,
            Shape::Bull { corner_radius: 1.2 },
            Shape::Cone {
                slope: 0.8,
                tip_radius: 0.7,
            },
        ];
        for shape in shapes {
            let c = tool(shape, 2.8, 4.);
            for dir in [-1, 1] {
                let m = chord([-4., -3., -1.], [4., 3., 2.], c, dir);
                let pose = |t: f64| std::array::from_fn(|i| m.from[i] + t * (m.to[i] - m.from[i]));
                let stock = SweptStock::new(vec![BLOCK], vec![m]);
                let split = SweptStock::new(
                    vec![BLOCK],
                    vec![
                        chord(m.from, pose(0.43), c, dir),
                        chord(pose(0.43), m.to, c, dir),
                    ],
                );
                for (x, y) in [
                    (-4., -3.),
                    (0.1, -0.18),
                    (0.7, 1.6),
                    (-1.6, 0.8),
                    (4.8, 4.3),
                ] {
                    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
                    for j in 0..=60000 {
                        let [cx, cy, cz] = pose(f64::from(j) / 60000.);
                        let d = (cx - x).hypot(cy - y);
                        if d > c.radius {
                            continue;
                        }
                        let tip = cz + f64::from(dir) * height_at_radius(c, d);
                        let back = cz + f64::from(dir) * c.flute_length;
                        low = low.min(tip.min(back));
                        high = high.max(tip.max(back));
                    }
                    let col = stock.intervals(x, y, 1, 0., -10., 10.);
                    let cut = split.intervals(x, y, 2, 0., -10., 10.);
                    assert_eq!(col.len(), 2);
                    near(col[0][1], low, 0.0001);
                    near(col[1][0], high, 0.0001);
                    near(col[0][1], cut[0][1], 1e-12);
                    near(col[1][0], cut[1][0], 1e-12);
                }
            }
        }
    }

    #[test]
    fn unknown_history_is_conservative_and_rapid_or_stationary_moves_never_cut() {
        let unknown = tool(Shape::Unsupported, 1., 2.);
        let mut m = chord([-2., 0., -2.], [2., 0., -2.], unknown, 1);
        let remote = Bounds {
            min: [9., 9., 9.],
            max: [10., 10., 10.],
        };
        let cut = chord([-1., 0., 0.], [1., 0., 0.], tool(Shape::Flat, 2., 5.), 1);
        let mut rapid = cut;
        rapid.rapid = true;
        let mut dwell = cut;
        dwell.to = dwell.from;
        let bounded = m;
        m.tool = None;
        let stock = SweptStock::new(vec![BLOCK], vec![rapid, dwell, bounded, m]);
        assert!(!stock.has_unknown_before(2, BLOCK));
        assert!(!stock.has_unknown_before(3, remote));
        assert!(stock.has_unknown_before(3, BLOCK));
        assert!(stock.has_unknown_before(4, remote));
        assert_eq!(stock.intervals(0., 0., 4, 0., -10., 10.), vec![[-10., 10.]]);
    }

    #[test]
    fn extreme_travel_uses_bounded_spatial_index_and_replays_out_of_order() {
        let b = Bounds {
            min: [-1e6, -1e6, -5.],
            max: [1e6, 1e6, 5.],
        };
        let cutter = tool(Shape::Flat, 1., 2.);
        let long = chord([-9e5, -9e5, 0.], [9e5, 9e5, 0.], cutter, 1);
        let stock = SweptStock::new(vec![b], vec![long]);
        assert!(stock.tiles.is_empty());
        assert_eq!(
            stock.intervals(0., 0., 1, 0., -5., 5.),
            vec![[-5., 0.], [2., 5.]]
        );
        assert_eq!(stock.intervals(0., 0., 0, 0.1, -5., 5.), vec![[-5., 5.]]);
    }
}
