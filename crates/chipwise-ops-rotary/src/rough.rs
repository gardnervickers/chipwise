//! Roughing a bar toward the part in cylinder levels about the rotary axis.
//!
//! The levels are coaxial cylinders, as the planes of a three-axis level
//! rough are. Each level is cut by straight strokes along the axis with the
//! tool radial and the rotary still, stepping around the axis between
//! strokes. A stroke is a fixed-axis line, the cheapest motion to locate,
//! check and take out of the stock model; only the short steps between
//! strokes turn the rotary.
//!
//! One height profile per stroke line says how far in the cutter may go
//! along it without touching the part and its allowance. A level cuts a
//! stroke only where that profile is below the level above, which is where
//! stock is left, and follows the higher of the level and the profile. The
//! part is therefore located once per stroke line, not once per pose.
//!
//! With the stock in process at hand, a stroke is also cut only where that
//! stock still stands above its path, so what earlier operations removed is
//! not cut again. Areas apart from each other are separate pieces that start
//! and end over the bar, which the linker joins through open air at rapid.

use chipwise_camcore::{
    chart::OffsetModel,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{FingerprintHasher, MoveFeeds, OpInput, PlanEnv, PlanError, PlanErrorKind, Stage},
};
use chipwise_contact::{
    AdaptiveInterval, AdaptiveOptions, AdaptivePath, Guide, GuideAxes, GuideProjection, Locator,
};
use chipwise_geom::{Aabb2, Point2, Polyline3, Unit3};
use chipwise_stockview::{Grid2, PlaneFrame, StockView};
use chipwise_toolpath::{Feed, MoveKind, MoveTag, PoseSample};

const MAX_LEVELS: f64 = 10_000.0;
const MAX_STROKES: f64 = 100_000.0;
const MAX_RAMP_LEGS: usize = 2_000;
/// Height above the bar at which the first ramp starts, in millimetres.
const ENTRY_CLEARANCE_MM: f64 = 1.0;
/// Least height above the level just cut at which travel and ramps start.
const RAMP_CLEARANCE_MM: f64 = 0.5;
/// Height kept above the ridges the strokes of the level above left.
const RIDGE_CLEARANCE_MM: f64 = 0.2;
/// Stock thinner than this above a level is not worth a stroke, in mm.
const WORTH_CUTTING_MM: f64 = 0.02;
/// A stroke shorter than this is plunged instead of ramped, in mm.
const SHORTEST_RAMP_MM: f64 = 0.5;
/// Width within which a wall across a stroke is located, in millimetres.
const WALL_BRACKET_MM: f64 = 0.05;
/// Height by which a simplified profile may differ from the located one.
const PROFILE_FIT_MM: f64 = 0.01;
/// Depth by which the chord of a step around the axis may dip, in mm.
const STEP_CHORD_MM: f64 = 0.01;
/// Finest and coarsest spacing at which the stock in process is read under
/// the cutter, in millimetres. It is a quarter of the cutter's radius.
const STOCK_PITCH_MM: [f64; 2] = [0.25, 1.0];
/// Poses nearer than this are one pose, in millimetres.
const SAME_PLACE_MM: f64 = 1e-7;

/// Use the same resolution for chart stations, material levels and pose
/// deduplication before deriving walls and ramp feeds. A nearest-grid
/// reading can move half a step either way. The profile reserves this
/// error in its fit and expands wall brackets toward the lower side.
fn settled(value: f64) -> f64 {
    let steps = SAME_PLACE_MM.recip();
    (value * steps).round() / steps
}

/// Stations around a ring at which the stock in process is read.
const RING_STOCK_STATIONS: usize = 72;
/// Most a ring goes down in one plunge on its way into a level, in mm.
const RING_STEP_DOWN_MM: f64 = 0.5;
/// Finest and coarsest spacing around the axis of the lines the part is
/// located along for rings, in millimetres at the bar's surface. It is half
/// the cutter's radius.
const RING_LINE_PITCH_MM: [f64; 2] = [0.5, 2.0];

/// Rough the bar down toward the part in levels around the rotary axis.
///
/// The band is the chart range along the axis that the tool's centre
/// covers; every level goes all the way round. Levels are chart levels:
/// signed distances from the chart's reference radius. This pattern supplies
/// the exact radial poses. Use [`chipwise_camcore::axis::SolverAxes`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotaryLevels {
    /// First and last chart position along the axis, in millimetres.
    pub axial: [f64; 2],
    /// Chart arc position of the first stroke, in millimetres.
    pub start_arc: f64,
    /// Chart level of the material surface, above every level cut.
    pub top_level: f64,
    /// Chart level of the deepest level.
    pub bottom_level: f64,
    /// Largest level change between levels, in millimetres.
    pub stepdown: f64,
    /// Largest distance between neighbouring strokes, in millimetres,
    /// measured around the axis at the top of the level being cut.
    pub stepover: f64,
    /// Steepest descent of the ramp into each level, in radians.
    pub ramp_angle: f64,
    /// Which way the cuts of a level run.
    pub passes: Passes,
}

/// Which way the cuts of a level run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passes {
    /// Straight strokes along the axis with the rotary still, stepping
    /// around the axis between strokes.
    Along,
    /// Rings around the axis with the rotary turning, stepping along the
    /// axis between rings. The stepover is then the distance between rings.
    Around,
}

/// Cut in the generated order.
pub fn link_options() -> chipwise_camcore::link::LinkOptions {
    crate::finish::link_options()
}

/// Heights along a stroke line as `[axial position, chart level]`, by
/// increasing position.
type Profile = Vec<[f64; 2]>;

fn height(profile: &[[f64; 2]], u: f64) -> f64 {
    let after = profile.partition_point(|point| point[0] <= u);
    let Some(before) = after.checked_sub(1) else {
        return profile[0][1];
    };
    let [u0, z0] = profile[before];
    if u0 == u {
        // On a corner, or on a wall across the line: the highest of it.
        return profile[..=before]
            .iter()
            .rev()
            .take_while(|point| point[0] == u)
            .fold(z0, |high, point| high.max(point[1]));
    }
    match profile.get(after) {
        Some(&[u1, z1]) => z0 + (z1 - z0) * (u - u0) / (u1 - u0),
        None => z0,
    }
}

/// The higher of a profile and a straight line, travelling from one axial
/// position to another, as the corners of that path.
fn upper(profile: &[[f64; 2]], from: [f64; 2], to: [f64; 2]) -> Vec<[f64; 2]> {
    let ([lo, c_lo], [hi, c_hi]) = if from[0] <= to[0] {
        (from, to)
    } else {
        (to, from)
    };
    let line = |u: f64| {
        if hi > lo {
            c_lo + (c_hi - c_lo) * (u - lo) / (hi - lo)
        } else {
            c_lo.max(c_hi)
        }
    };
    // The profile between the two positions. An end on a wall across the
    // line takes the wall's side toward the other end, a located height:
    // from the top of the wall the path would slant over the floor beside
    // it and leave a wedge uncut.
    let mut cut = vec![[lo, height(profile, lo)]];
    if hi > lo {
        let after = profile.partition_point(|point| point[0] <= lo);
        if let Some(&[u, z]) = after.checked_sub(1).map(|last| &profile[last])
            && u == lo
        {
            cut[0][1] = z;
        }
        cut.extend(
            profile
                .iter()
                .copied()
                .filter(|point| point[0] > lo && point[0] < hi),
        );
        let at = profile.partition_point(|point| point[0] < hi);
        cut.push(match profile.get(at) {
            Some(&[u, z]) if u == hi => [hi, z],
            _ => [hi, height(profile, hi)],
        });
    }
    let mut corners: Vec<[f64; 2]> = Vec::with_capacity(cut.len() + 2);
    let mut add = |point: [f64; 2]| {
        if corners.last() == Some(&point) {
            return;
        }
        // Keep only the corners.
        while let [.., a, b] = corners[..] {
            let run = point[0] - a[0];
            let straight =
                run > 0.0 && (a[1] + (point[1] - a[1]) * (b[0] - a[0]) / run - b[1]).abs() <= 1e-9;
            if !straight {
                break;
            }
            corners.pop();
        }
        corners.push(point);
    };
    let mut previous: Option<(f64, f64)> = None;
    for [u, z] in cut {
        let above = z - line(u);
        if let Some((before, was)) = previous
            && was * above < 0.0
        {
            let cross = before + (u - before) * was / (was - above);
            add([cross, line(cross)]);
        }
        add([u, line(u) + above.max(0.0)]);
        previous = Some((u, above));
    }
    if from[0] > to[0] {
        corners.reverse();
    }
    corners
}

/// The axial range that holds every part of a profile lower than a level.
fn below(profile: &[[f64; 2]], level: f64) -> Option<[f64; 2]> {
    let mut range: Option<[f64; 2]> = None;
    for pair in profile.windows(2) {
        let ([u0, z0], [u1, z1]) = (pair[0], pair[1]);
        let cross = || u0 + (u1 - u0) * (level - z0) / (z1 - z0);
        let piece = match (z0 < level, z1 < level) {
            (true, true) => [u0, u1],
            (true, false) => [u0, cross()],
            (false, true) => [cross(), u1],
            (false, false) => continue,
        };
        range = Some(range.map_or(piece, |[low, high]| [low.min(piece[0]), high.max(piece[1])]));
    }
    range.filter(|[low, high]| high > low)
}

/// A located guide as a profile that is nowhere lower than the located
/// heights. A position on it is `first` plus `scale` times the distance
/// along the guide. An interval without a chord certificate, such as a wall
/// across the stroke, takes the higher of its ends. Positions and heights
/// are [settled].
fn profile(
    path: &AdaptivePath,
    first: f64,
    scale: f64,
    bottom: f64,
) -> Result<Profile, &'static str> {
    if path.samples.is_empty() || path.intervals.len() != path.samples.len() - 1 {
        return Err("The located guide has incomplete intervals.");
    }
    let mut points = Profile::with_capacity(path.samples.len());
    let level = |index: usize| settled(bottom + path.samples[index].contact.t);
    for (index, sample) in path.samples.iter().enumerate() {
        let mut u = settled(first + sample.s * scale);
        if !u.is_finite() || !level(index).is_finite() {
            return Err("The located guide has a non-finite position or height.");
        }
        let certified = |interval: usize| {
            matches!(
                path.intervals.get(interval),
                None | Some(AdaptiveInterval::Certified { .. })
            )
        };
        // Carry both sides of a vertical edge together. Even if a
        // measurement rounded inward the high side still covers the
        // original bracket. Two high neighbours already cover both sides.
        let falling = index > 0 && !certified(index - 1) && level(index - 1) > level(index);
        let rising = !certified(index) && level(index + 1) > level(index);
        if rising != falling {
            u += if rising {
                -SAME_PLACE_MM
            } else {
                SAME_PLACE_MM
            };
        }
        if points.last().is_some_and(|prior| prior[0] > u) {
            return Err("The guide cannot separate adjacent walls at the pose resolution.");
        }
        // The interval before this sample holds its higher end up to here.
        if falling {
            points.push([u, level(index - 1)]);
        }
        points.push([u, level(index)]);
        if rising {
            points.push([u, level(index + 1)]);
        }
    }
    // Drop points a chord follows within the fit, less what settling may
    // have taken off a height, then raise by the fit.
    let mut keep = vec![false; points.len()];
    let mut spans = vec![(0, points.len() - 1)];
    while let Some((start, end)) = spans.pop() {
        keep[start] = true;
        keep[end] = true;
        let ([u0, z0], [u1, z1]) = (points[start], points[end]);
        // A fitted segment can shift horizontally by up to one and a
        // half steps at a wall. Convert that uncertainty to height.
        let slope = if u1 > u0 {
            (z1 - z0).abs() / (u1 - u0)
        } else {
            0.0
        };
        let reserve = (0.5 + 1.5 * slope) * SAME_PLACE_MM;
        let worst = (start + 1..end)
            .map(|i| {
                let chord = if u1 > u0 {
                    z0 + (z1 - z0) * (points[i][0] - u0) / (u1 - u0)
                } else {
                    z0.max(z1)
                };
                (i, (points[i][1] - chord).abs())
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((split, off)) = worst
            && off > PROFILE_FIT_MM - reserve
        {
            spans.push((start, split));
            spans.push((split, end));
        }
    }
    let result: Profile = points
        .into_iter()
        .zip(keep)
        .filter(|(_, keep)| *keep)
        .map(|([u, z], _)| [u, z + PROFILE_FIT_MM])
        .collect();
    for sample in &path.samples {
        if height(&result, first + sample.s * scale) < bottom + sample.contact.t {
            return Err("The fitted roughing profile falls below a located height.");
        }
    }
    Ok(result)
}

/// One line of cut of a level: a stroke along the axis at one arc, or a
/// ring around it at one axial position. Positions on it run along the
/// axis for a stroke and in unwrapped chart arc for a ring.
struct Track {
    /// The chart arc of a stroke, or the axial position of a ring.
    across: f64,
    /// First and last position on the track.
    range: [f64; 2],
    profile: Profile,
    /// The top of the stock in process under the cutter along the track, as
    /// `[position, chart level]` stations, when that stock is known.
    stock: Option<Vec<[f64; 2]>>,
}

/// The top of the stock under a cutter of a radius along a stroke line that
/// starts at `start` with the tool along `axis`, at stations from `first`
/// to `last`. Heights are read from `bottom`, the chart level of `start`,
/// and [settled].
fn stock_tops(
    stock: &dyn StockView,
    start: chipwise_geom::Point3,
    along: Unit3,
    axis: Unit3,
    [first, last]: [f64; 2],
    bottom: f64,
    radius: f64,
) -> Result<Vec<[f64; 2]>, String> {
    let pitch = (0.25 * radius).clamp(STOCK_PITCH_MM[0], STOCK_PITCH_MM[1]);
    let length = last - first;
    let across = Unit3::new(axis.get().cross(along.get())).ok_or("The stroke has no direction")?;
    let frame = PlaneFrame::from_axes(start, along, across, 1e-8).map_err(|e| e.to_string())?;
    let columns = ((length + 2.0 * radius) / pitch).ceil().max(1.0) as usize;
    let rows = (2.0 * radius / pitch).ceil().max(1.0) as usize;
    let grid = Grid2::new(
        Aabb2 {
            min: Point2::new(-radius, -radius),
            max: Point2::new(length + radius, radius),
        },
        [columns, rows],
    )
    .map_err(|error| error.to_string())?;
    let field = stock
        .heightfield(&frame, grid)
        .map_err(|error| error.to_string())?;
    // A cell counts when the cutter can reach any of it.
    let reach = radius + pitch;
    let stations = (length / pitch).ceil().max(1.0) as usize;
    Ok((0..=stations)
        .map(|station| {
            let x = length * station as f64 / stations as f64;
            let mut top = f64::NEG_INFINITY;
            for row in 0..rows {
                for column in 0..columns {
                    let Some(centre) = grid.center(column, row) else {
                        continue;
                    };
                    if centre.distance(Point2::new(x, 0.0)) <= reach
                        && let Some(Some(height)) = field.heights_mm.get(column + columns * row)
                    {
                        top = top.max(*height);
                    }
                }
            }
            [first + x, settled(bottom + top)]
        })
        .collect())
}

/// The axial range over which stock stands more than `worth` above a
/// level's path, and the highest it stands there. The stock is no higher
/// than `above`, which the level above cut down to.
fn standing(
    stock: &[[f64; 2]],
    floor: &[[f64; 2]],
    above: f64,
    worth: f64,
) -> Option<([f64; 2], f64)> {
    let step = stock
        .windows(2)
        .map(|pair| pair[1][0] - pair[0][0])
        .next()?;
    let mut found: Option<([f64; 2], f64)> = None;
    for &[u, top] in stock {
        let top = top.min(above);
        if top > height(floor, u) + worth {
            let ([low, high], highest) = found.unwrap_or(([u, u], top));
            found = Some(([low.min(u - step), high.max(u + step)], highest.max(top)));
        }
    }
    found
}

/// A range of a track to cut at a level.
struct Cut<'a> {
    track: &'a Track,
    range: [f64; 2],
    /// The highest the stock stands over the range, no higher than the
    /// level above.
    top: f64,
    /// Cuts of one run are neighbours, each reached from the one before.
    run: usize,
}

/// The ranges of a profile that lie below a level, longer than `least`.
fn under(profile: &[[f64; 2]], level: f64, least: f64) -> Vec<[f64; 2]> {
    let mut ranges: Vec<[f64; 2]> = Vec::new();
    for pair in profile.windows(2) {
        let ([u0, z0], [u1, z1]) = (pair[0], pair[1]);
        let cross = || u0 + (u1 - u0) * (level - z0) / (z1 - z0);
        let piece = match (z0 <= level, z1 <= level) {
            (true, true) => [u0, u1],
            (true, false) => [u0, cross()],
            (false, true) => [cross(), u1],
            (false, false) => continue,
        };
        match ranges.last_mut() {
            Some(last) if piece[0] <= last[1] => last[1] = last[1].max(piece[1]),
            _ => ranges.push(piece),
        }
    }
    ranges.retain(|[low, high]| high - low > least);
    ranges
}

/// The kind and feed of a fed move between two `[axial position, chart arc,
/// chart level]` places, the tool radial at each. A descending cut or ramp
/// goes down the tool axis no faster than the plunge feed, and one with no
/// travel across the axis is a plunge. Leads keep their feed: the rough holds
/// each one clear above the stock.
fn fed(
    feeds: &MoveFeeds,
    reference: f64,
    kind: MoveKind,
    from: [f64; 3],
    to: [f64; 3],
) -> (MoveKind, f64) {
    let programmed = match kind {
        MoveKind::Ramp => feeds.ramp,
        MoveKind::Plunge => feeds.plunge,
        MoveKind::Lead => feeds.lead,
        _ => feeds.cut,
    };
    let descent = from[2] - to[2];
    if !matches!(kind, MoveKind::Cut | MoveKind::Ramp) || descent <= 0.0 {
        return (kind, programmed);
    }
    // Around the axis the tip travels at its radius; the lower end's is
    // the shorter way across, and so the steeper reading.
    let radius = reference + to[2];
    let sideways = chipwise_trig::hypot(to[0] - from[0], (to[1] - from[1]) * radius / reference);
    if sideways <= SAME_PLACE_MM {
        return (MoveKind::Plunge, feeds.plunge);
    }
    (
        kind,
        programmed.min(feeds.plunge * chipwise_trig::hypot(descent, sideways) / descent),
    )
}

/// The motion so far and where the tool is.
struct Motion<'a, 'c> {
    ctx: &'a PatternCtx<'c>,
    feeds: &'a MoveFeeds,
    reference: f64,
    passes: Passes,
    samples: Vec<PoseSample>,
    /// Finished pieces, each one continuous motion with its own entry.
    pieces: Vec<Vec<PoseSample>>,
    /// Position on the track, the track and the chart level of the last
    /// pose.
    at: Option<[f64; 3]>,
}

impl Motion<'_, '_> {
    /// Axial position and chart arc of a position on a track.
    fn place(&self, at: f64, across: f64) -> [f64; 2] {
        match self.passes {
            Passes::Along => [at, across],
            Passes::Around => [across, at],
        }
    }

    /// Move to a position on a track at a level. A move that turns about
    /// the axis is cut into chords that dip below its path by at most the
    /// step chord allowance.
    fn push(&mut self, at: f64, across: f64, level: f64, kind: MoveKind) -> Result<(), PlanError> {
        if self.at == Some([at, across, level]) {
            return Ok(());
        }
        let [u, arc] = self.place(at, across);
        let from = self
            .at
            .map(|[at, across, level]| (self.place(at, across), level));
        let chords = from.map_or(1, |([_, from_arc], from_level)| {
            let radius = self.reference + level.max(from_level);
            let angle = ((arc - from_arc) / self.reference).abs();
            let widest = (8.0 * STEP_CHORD_MM / radius)
                .sqrt()
                .min(std::f64::consts::FRAC_PI_4);
            (angle / widest).ceil().max(1.0) as usize
        });
        let start = from.map_or([u, arc, level], |([u, arc], level)| [u, arc, level]);
        let (kind, feed) = fed(self.feeds, self.reference, kind, start, [u, arc, level]);
        for chord in 1..=chords {
            let (u, arc, level) = match from {
                Some(([from_u, from_arc], from_level)) if chord < chords => {
                    let t = chord as f64 / chords as f64;
                    (
                        from_u + (u - from_u) * t,
                        from_arc + (arc - from_arc) * t,
                        from_level + (level - from_level) * t,
                    )
                }
                _ => (u, arc, level),
            };
            self.pose(u, arc, level, kind, feed)?;
        }
        self.at = Some([at, across, level]);
        Ok(())
    }

    fn pose(
        &mut self,
        u: f64,
        arc: f64,
        level: f64,
        kind: MoveKind,
        feed: f64,
    ) -> Result<(), PlanError> {
        let lifted = self
            .ctx
            .chart
            .lift(Point2::new(u, arc), level)
            .map_err(|error| {
                PlanError::new(
                    self.ctx.op,
                    Stage::Chart,
                    None,
                    PlanErrorKind::InvalidInput,
                    error.to_string(),
                )
            })?;
        // Two positions on a track can be one place: a ring ends where it
        // began, and a corner can fall a rounding error from the last.
        if self.samples.last().is_some_and(|last| {
            last.tip.distance(lifted.point) <= SAME_PLACE_MM
                && last.axis.get().distance(lifted.normal.get()) <= SAME_PLACE_MM
        }) {
            return Ok(());
        }
        let feed = Feed::PerMinute(feed);
        self.samples.push(PoseSample {
            tip: lifted.point,
            axis: lifted.normal,
            // The first pose is where the piece starts, not a move.
            kind: if self.samples.is_empty() {
                MoveKind::Cut
            } else {
                kind
            },
            feed,
            contact: None,
            tag: MoveTag::default(),
        });
        Ok(())
    }

    /// End the piece in hand. The next pose starts another.
    fn split(&mut self) {
        let samples = std::mem::take(&mut self.samples);
        if samples.len() >= 2 {
            self.pieces.push(samples);
        }
        self.at = None;
    }

    /// Moves along a track through `[position, level]` corners.
    fn line(&mut self, across: f64, corners: &[[f64; 2]], kind: MoveKind) -> Result<(), PlanError> {
        for &[at, level] in corners {
            self.push(at, across, level, kind)?;
        }
        Ok(())
    }
}

impl RotaryLevels {
    fn error(ctx: &PatternCtx<'_>, kind: PlanErrorKind, message: impl Into<String>) -> PlanError {
        PlanError::new(ctx.op, Stage::Pattern, None, kind, message)
    }

    /// The chart levels to cut, from the first below the surface down.
    fn levels(&self, ctx: &PatternCtx<'_>, reference: f64) -> Result<Vec<f64>, PlanError> {
        let invalid = |message: &str| Self::error(ctx, PlanErrorKind::InvalidInput, message);
        let [first, last] = self.axial;
        if !(first.is_finite() && last.is_finite() && first < last) {
            return Err(invalid("Give the axial range as two increasing positions."));
        }
        if !(self.start_arc.is_finite() && self.bottom_level.is_finite()) {
            return Err(invalid("The start arc and deepest level must be finite."));
        }
        if !(self.top_level.is_finite() && self.top_level > self.bottom_level) {
            return Err(invalid(
                "The material surface must be above the deepest level.",
            ));
        }
        let positive = |value: f64| value.is_finite() && value > 0.0;
        if !positive(self.stepdown) || !positive(self.stepover) {
            return Err(invalid(
                "Stepdown and stepover must be finite and positive.",
            ));
        }
        if !(self.ramp_angle > 0.0 && self.ramp_angle < std::f64::consts::FRAC_PI_2) {
            return Err(invalid("The ramp angle must be between 0° and 90°."));
        }
        if reference + self.bottom_level <= 0.0 {
            return Err(invalid("The deepest level is at or below the rotary axis."));
        }
        let travel = self.top_level - self.bottom_level;
        let count = (travel / self.stepdown).ceil().max(1.0);
        if count > MAX_LEVELS {
            return Err(invalid("The stepdown is too fine for the stock."));
        }
        Ok((1..=count as u32)
            .map(|index| {
                if f64::from(index) == count {
                    self.bottom_level
                } else {
                    self.top_level - travel * f64::from(index) / count
                }
            })
            .collect())
    }

    /// Locate the stroke lines of one level. `from` is the arc of its first
    /// stroke and `forward` the way it steps around the axis.
    #[allow(clippy::too_many_arguments)]
    fn strokes(
        &self,
        ctx: &PatternCtx<'_>,
        env: &PlanEnv<'_>,
        locator: &Locator<'_>,
        reference: f64,
        above: f64,
        from: f64,
        forward: bool,
    ) -> Result<Vec<Track>, PlanError> {
        let period = std::f64::consts::TAU * reference;
        // Strokes are farthest apart at the top of the level.
        let count = (std::f64::consts::TAU * (reference + above) / self.stepover)
            .ceil()
            .max(3.0);
        if count > MAX_STROKES {
            return Err(Self::error(
                ctx,
                PlanErrorKind::ToleranceNotAchievable,
                "The stepover is too fine for the stock.",
            ));
        }
        let count = count as u32;
        let step = if forward { period } else { -period } / f64::from(count);
        let [first, last] = self.axial;
        let lift = |u: f64, arc: f64| {
            ctx.chart
                .lift(Point2::new(u, arc), self.bottom_level)
                .map_err(|error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Chart,
                        None,
                        PlanErrorKind::InvalidInput,
                        error.to_string(),
                    )
                })
        };
        let radius = env.assembly.cutter().profile().max_radius();
        let mut lines: Vec<(f64, Polyline3, Unit3)> = Vec::with_capacity(count as usize);
        let mut stocks = Vec::with_capacity(count as usize);
        for index in 0..count {
            let arc = from + step * f64::from(index);
            let (start, end) = (lift(first, arc)?, lift(last, arc)?);
            let stock = env
                .stock
                .map(|stock| {
                    let along = Unit3::new(end.point - start.point)
                        .ok_or("The band has no length".to_owned())?;
                    stock_tops(
                        stock,
                        start.point,
                        along,
                        start.normal,
                        self.axial,
                        self.bottom_level,
                        radius,
                    )
                })
                .transpose()
                .map_err(|error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        Some(start.point),
                        PlanErrorKind::InvalidInput,
                        format!("The stock in process could not be read under a stroke. {error}"),
                    )
                })?;
            stocks.push(stock);
            let path = Polyline3::new(vec![start.point, end.point]).map_err(|error| {
                Self::error(ctx, PlanErrorKind::InvalidInput, error.to_string())
            })?;
            lines.push((arc, path, start.normal));
        }
        let guides: Vec<_> = lines
            .iter()
            .map(|(_, path, axis)| Guide {
                path,
                axes: GuideAxes::Fixed(*axis),
                projection: GuideProjection::ToolAxis,
                t_min: 0.0,
                t_max: self.top_level - self.bottom_level + ENTRY_CLEARANCE_MM,
            })
            .collect();
        let options = AdaptiveOptions {
            initial_spacing: 1.0,
            minimum_step: WALL_BRACKET_MM,
            max_depth: 12,
        };
        locator
            .sample_guides(&guides, &options, &env.tolerance)
            .into_iter()
            .zip(&lines)
            .zip(stocks)
            .map(|((located, (arc, path, _)), stock)| {
                let located = located.map_err(|error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Contact,
                        Some(path.points()[0]),
                        PlanErrorKind::InvalidInput,
                        format!("The part could not be located under a stroke. {error}"),
                    )
                })?;
                Ok(Track {
                    across: *arc,
                    range: self.axial,
                    profile: profile(&located, first, 1.0, self.bottom_level).map_err(
                        |message| Self::error(ctx, PlanErrorKind::ToleranceNotAchievable, message),
                    )?,
                    stock,
                })
            })
            .collect()
    }

    /// The rings of every level: one around the axis at each step along the
    /// band, starting and ending at the start arc. The part under a ring is
    /// the same at every level, so the rings are made once.
    ///
    /// The part is located along straight lines down the band, spaced
    /// around the axis, as for strokes: a fixed-axis line is cheap to
    /// locate and certify, and a ring with the tool turning is not. Between
    /// two lines a ring's profile takes the higher of them.
    fn rings(
        &self,
        ctx: &PatternCtx<'_>,
        env: &PlanEnv<'_>,
        locator: &Locator<'_>,
        reference: f64,
    ) -> Result<Vec<Track>, PlanError> {
        let period = std::f64::consts::TAU * reference;
        let [first, last] = self.axial;
        let count = ((last - first) / self.stepover).ceil().max(1.0);
        if count > MAX_STROKES {
            return Err(Self::error(
                ctx,
                PlanErrorKind::ToleranceNotAchievable,
                "The stepover is too fine for the band.",
            ));
        }
        let count = count as u32;
        let failed = |stage, error: String| {
            PlanError::new(ctx.op, stage, None, PlanErrorKind::InvalidInput, error)
        };
        let lift = |u: f64, arc: f64| {
            ctx.chart
                .lift(Point2::new(u, arc), self.bottom_level)
                .map_err(|error| failed(Stage::Chart, error.to_string()))
        };
        let radius = env.assembly.cutter().profile().max_radius();
        let pitch = (0.5 * radius).clamp(RING_LINE_PITCH_MM[0], RING_LINE_PITCH_MM[1]);
        let lines = (std::f64::consts::TAU * (reference + self.top_level) / pitch)
            .ceil()
            .max(8.0) as usize;
        let arc_of = |line: usize| self.start_arc + period * line as f64 / lines as f64;
        let mut paths = Vec::with_capacity(lines);
        for line in 0..lines {
            let (start, end) = (lift(first, arc_of(line))?, lift(last, arc_of(line))?);
            let path = Polyline3::new(vec![start.point, end.point])
                .map_err(|error| failed(Stage::Pattern, error.to_string()))?;
            paths.push((path, start.normal));
        }
        let guides: Vec<_> = paths
            .iter()
            .map(|(path, axis)| Guide {
                path,
                axes: GuideAxes::Fixed(*axis),
                projection: GuideProjection::ToolAxis,
                t_min: 0.0,
                t_max: self.top_level - self.bottom_level + ENTRY_CLEARANCE_MM,
            })
            .collect();
        let options = AdaptiveOptions {
            initial_spacing: 1.0,
            minimum_step: WALL_BRACKET_MM,
            max_depth: 12,
        };
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let along: Vec<Profile> = locator
            .sample_guides(&guides, &options, &env.tolerance)
            .into_iter()
            .zip(&paths)
            .map(|(located, (path, _))| {
                let located = located.map_err(|error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Contact,
                        Some(path.points()[0]),
                        PlanErrorKind::InvalidInput,
                        format!("The part could not be located under a ring. {error}"),
                    )
                })?;
                profile(&located, first, 1.0, self.bottom_level).map_err(|message| {
                    Self::error(ctx, PlanErrorKind::ToleranceNotAchievable, message)
                })
            })
            .collect::<Result<_, PlanError>>()?;
        let mut rings = Vec::with_capacity(count as usize + 1);
        for index in 0..=count {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let u = first + (last - first) * f64::from(index) / f64::from(count);
            let heights: Vec<f64> = along.iter().map(|line| height(line, u)).collect();
            // Between two lines, the higher of them.
            let mut around = Profile::with_capacity(2 * lines);
            for line in 0..lines {
                let high = heights[line].max(heights[(line + 1) % lines]);
                around.push([arc_of(line), high]);
                around.push([arc_of(line + 1), high]);
            }
            let stock = env
                .stock
                .map(|model| {
                    (0..=RING_STOCK_STATIONS)
                        .map(|station| {
                            let arc =
                                self.start_arc + period * station as f64 / RING_STOCK_STATIONS as f64;
                            let at = lift(u, arc)?;
                            let along = Unit3::new(lift(u + 1.0, arc)?.point - at.point)
                                .ok_or_else(|| failed(Stage::Chart, "The chart has no axis".into()))?;
                            let top = stock_tops(
                                model,
                                at.point,
                                along,
                                at.normal,
                                [0.0, 0.0],
                                self.bottom_level,
                                // Wide enough to meet the next station's reach.
                                radius + 0.5 * period / RING_STOCK_STATIONS as f64,
                            )
                            .map_err(|error| {
                                failed(
                                    Stage::Pattern,
                                    format!(
                                        "The stock in process could not be read under a ring. {error}"
                                    ),
                                )
                            })?;
                            Ok([arc, top[0][1]])
                        })
                        .collect::<Result<Vec<_>, PlanError>>()
                })
                .transpose()?;
            rings.push(Track {
                across: u,
                range: [self.start_arc, self.start_arc + period],
                profile: around,
                stock,
            });
        }
        Ok(rings)
    }

    /// What is left to cut on the tracks of a level, in cutting order.
    ///
    /// A stroke along the axis is cut over the whole range that holds
    /// everything left on it, riding over the part where that stands above
    /// the level: a fixed-axis move is cheap wherever it goes. A ring is cut
    /// only where the part is below the level, so the tool stays at the
    /// level and every cut is a plain turn about the axis; what stands
    /// between the level and the part there is left for the levels' steps.
    fn cuts<'a>(&self, tracks: &[&'a Track], level: f64, above: f64, worth: f64) -> Vec<Cut<'a>> {
        // The ranges left on each track.
        let mut left: Vec<Vec<([f64; 2], f64)>> = tracks
            .iter()
            .map(|track| {
                let floor = upper(
                    &track.profile,
                    [track.range[0], level],
                    [track.range[1], level],
                );
                let standing = |range: [f64; 2]| {
                    let Some(stock) = &track.stock else {
                        return Some((range, above));
                    };
                    let ([low, high], top) = standing(stock, &floor, above, worth)?;
                    let range = [range[0].max(low), range[1].min(high)];
                    (range[1] > range[0]).then_some((range, top))
                };
                match self.passes {
                    Passes::Along => below(&track.profile, above - WORTH_CUTTING_MM)
                        .and_then(standing)
                        .into_iter()
                        .collect(),
                    Passes::Around => under(&track.profile, level, SHORTEST_RAMP_MM)
                        .into_iter()
                        .filter_map(standing)
                        .collect(),
                }
            })
            .collect();
        let mut cuts = Vec::new();
        let mut run = 0;
        // Follow each run from track to track while the next track has a
        // range that overlaps the one just taken.
        while let Some(start) = left.iter().position(|ranges| !ranges.is_empty()) {
            let mut at: Option<[f64; 2]> = None;
            for (track, ranges) in tracks.iter().zip(&mut left).skip(start) {
                let next = match at {
                    None => (!ranges.is_empty()).then_some(0),
                    Some([low, high]) => ranges
                        .iter()
                        .position(|(range, _)| range[0] < high && range[1] > low),
                };
                let Some(next) = next else {
                    break;
                };
                let (range, top) = ranges.remove(next);
                at = Some(range);
                cuts.push(Cut {
                    track,
                    range,
                    top,
                    run,
                });
            }
            run += 1;
        }
        cuts
    }

    /// Ramp to and fro along a track's uncut range down to the level, then
    /// cut the range once at the level. The tool starts above one end.
    #[allow(clippy::too_many_arguments)]
    fn enter(
        &self,
        ctx: &PatternCtx<'_>,
        motion: &mut Motion<'_, '_>,
        arc: f64,
        floor: &[[f64; 2]],
        mut ends: [f64; 2],
        level: f64,
        mut ceiling: f64,
    ) -> Result<(), PlanError> {
        // A ring's positions are arcs at the reference radius; its path at
        // the level is shorter.
        let stretch = match self.passes {
            Passes::Along => 1.0,
            Passes::Around => (motion.reference + level) / motion.reference,
        };
        let length = (ends[1] - ends[0]).abs() * stretch;
        if length < SHORTEST_RAMP_MM {
            motion.push(ends[0], arc, height(floor, ends[0]), MoveKind::Plunge)?;
        } else if self.passes == Passes::Around {
            // A ring goes down in steps, each a short plunge and a turn at
            // one radius to and fro, at the ramp's average descent: a turn
            // at one radius is the cheap move, a ramp around the axis is
            // not.
            let drop = (length * chipwise_trig::tan(self.ramp_angle)).min(RING_STEP_DOWN_MM);
            let mut legs = 0;
            while ceiling > level {
                legs += 1;
                if legs > MAX_RAMP_LEGS {
                    return Err(Self::error(
                        ctx,
                        PlanErrorKind::InvalidInput,
                        "The way down into a level needs too many passes; use a steeper ramp.",
                    ));
                }
                ceiling = (ceiling - drop).max(level);
                motion.push(ends[0], arc, ceiling, MoveKind::Plunge)?;
                motion.push(ends[1], arc, ceiling, MoveKind::Cut)?;
                ends.swap(0, 1);
            }
        } else {
            let drop = length * chipwise_trig::tan(self.ramp_angle);
            let mut legs = 0;
            while ceiling > level {
                legs += 1;
                if legs > MAX_RAMP_LEGS {
                    return Err(Self::error(
                        ctx,
                        PlanErrorKind::InvalidInput,
                        "The ramp into a level needs too many passes; use a steeper ramp or a longer band.",
                    ));
                }
                let corners = upper(floor, [ends[0], ceiling], [ends[1], ceiling - drop]);
                motion.line(arc, &corners, MoveKind::Ramp)?;
                ceiling -= drop;
                ends.swap(0, 1);
            }
        }
        let corners = upper(floor, [ends[0], level], [ends[1], level]);
        motion.line(arc, &corners, MoveKind::Cut)
    }

    fn poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Result<Vec<Pass>, PlanError> {
        let invalid = |message: &str| Self::error(ctx, PlanErrorKind::InvalidInput, message);
        let Some(OffsetModel::Cylinder { radius: reference }) = ctx.chart.offset_model() else {
            return Err(invalid("Rotary roughing needs a cylinder chart."));
        };
        let levels = self.levels(ctx, reference)?;
        let locator = Locator::new(
            env.part_bvh,
            env.assembly.cutter(),
            job.allowance,
            &env.tolerance,
        )
        .map(|locator| locator.with_backend(env.scene.backend()))
        .map_err(|error| Self::error(ctx, PlanErrorKind::InvalidInput, error.to_string()))?;
        let safe = self.top_level + ENTRY_CLEARANCE_MM;
        let worth = WORTH_CUTTING_MM + env.stock.map_or(0.0, |stock| stock.sampling_error());
        let mut motion = Motion {
            ctx,
            feeds: &job.feeds,
            reference,
            passes: self.passes,
            samples: Vec::new(),
            pieces: Vec::new(),
            at: None,
        };
        let mut above = self.top_level;
        let mut clearance = ENTRY_CLEARANCE_MM;
        let mut arc = self.start_arc;
        let rings = match self.passes {
            Passes::Along => Vec::new(),
            Passes::Around => self.rings(ctx, env, &locator, reference)?,
        };
        // A ring stays at its level, so it cannot settle onto the part the
        // way a stroke does where the part stands just at a level, as a
        // picked floor does at the deepest. Rings therefore cut each level
        // higher by what the rough leaves on the part.
        let lift = match self.passes {
            Passes::Along => 0.0,
            Passes::Around => job.allowance + 2.0 * PROFILE_FIT_MM,
        };
        for (index, &level) in levels.iter().enumerate() {
            let level = level + lift;
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            // Alternate levels run opposite ways, so each starts where the
            // last one ended and, with strokes, the rotary never winds up.
            let forward = index % 2 == 0;
            let strokes;
            let tracks: Vec<&Track> = match self.passes {
                Passes::Along => {
                    strokes = self.strokes(ctx, env, &locator, reference, above, arc, forward)?;
                    strokes.iter().collect()
                }
                Passes::Around if forward => rings.iter().collect(),
                Passes::Around => rings.iter().rev().collect(),
            };
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            // What is left to cut at this level, as runs of neighbouring
            // tracks: each cut continues beside the one before it in its
            // run, and a new run is reached over the bar.
            let cuts = self.cuts(&tracks, level, above, worth);
            let mut run = None;
            for cut in &cuts {
                let (stroke, [low, high], top) = (cut.track, cut.range, cut.top);
                let beside = run.replace(cut.run) == Some(cut.run);
                let [first, last] = stroke.range;
                if self.passes == Passes::Along {
                    arc = stroke.across;
                }
                let arc = stroke.across;
                // The level's path along a stroke: the level, or the part
                // where it stands higher. A ring is cut only where the part
                // is below the level, and stays at it.
                let floor = match self.passes {
                    Passes::Along => upper(&stroke.profile, [first, level], [last, level]),
                    Passes::Around => vec![[first, level], [last, level]],
                };
                if beside
                    && self.passes == Passes::Around
                    && let Some([u, on, z]) = motion.at
                {
                    // A ring is cut only where the part is below the level.
                    // Come back along the ring just cut to where the next
                    // one is open before stepping across to it.
                    motion.push(u.clamp(low, high), on, z, MoveKind::Cut)?;
                }
                match motion.at {
                    Some([u, _, z]) if beside => {
                        // Step around the axis at the end of the last
                        // stroke, then cut out to the near end and back
                        // along the whole range.
                        let here = height(&floor, u);
                        let over = z.max(here);
                        motion.push(u, motion.at.map_or(arc, |at| at[1]), over, MoveKind::Cut)?;
                        motion.push(u, arc, over, MoveKind::Cut)?;
                        motion.push(u, arc, here, MoveKind::Plunge)?;
                        let (near, far) = if (u - low).abs() <= (u - high).abs() {
                            (low, high)
                        } else {
                            (high, low)
                        };
                        motion.line(
                            arc,
                            &upper(&floor, [u, level], [near, level]),
                            MoveKind::Cut,
                        )?;
                        motion.line(
                            arc,
                            &upper(&floor, [near, level], [far, level]),
                            MoveKind::Cut,
                        )?;
                    }
                    at => {
                        // Ramps start just above the stock that stands here.
                        let ceiling = top + clearance;
                        let ends = match at {
                            Some([u, ..]) if (u - high).abs() < (u - low).abs() => [high, low],
                            _ => [low, high],
                        };
                        let start = height(&stroke.profile, ends[0]).max(top) + clearance;
                        match at {
                            // A deeper level on the line the tool is on:
                            // travel along it just above the last level.
                            Some([u, on, _])
                                if on == arc
                                    && (self.passes == Passes::Along
                                        || (low..=high).contains(&u)) =>
                            {
                                let over = upper(&stroke.profile, [u, above], [ends[0], above])
                                    .into_iter()
                                    .map(|[u, z]| [u, z + clearance])
                                    .collect::<Vec<_>>();
                                motion.line(arc, &over, MoveKind::Lead)?;
                            }
                            // Elsewhere around the part: lift out of
                            // the cut and end the piece over the bar.
                            // The next piece starts over the bar too, so
                            // the linker joins the two through open air
                            // at rapid. A piece cannot start down in what
                            // this operation has cut: the linker judges
                            // an entry against stock from before it.
                            Some([u, on, _]) => {
                                motion.push(u, on, safe, MoveKind::Lead)?;
                                motion.split();
                                motion.push(ends[0], arc, safe, MoveKind::Lead)?;
                            }
                            None => {}
                        }
                        motion.push(ends[0], arc, start, MoveKind::Lead)?;
                        self.enter(ctx, &mut motion, arc, &floor, ends, level, ceiling)?;
                    }
                }
            }
            // Strokes leave ridges between their flat cuts: a flat a half
            // step from its centre is farther from the axis than the level.
            // Rings leave a true cylinder.
            let ridge = match self.passes {
                Passes::Along => {
                    let half = std::f64::consts::PI / tracks.len() as f64;
                    (reference + level) * (1.0 / chipwise_trig::cos(half) - 1.0)
                }
                Passes::Around => 0.0,
            };
            clearance = RAMP_CLEARANCE_MM.max(ridge + RIDGE_CLEARANCE_MM);
            above = level;
        }
        // End over the bar, as every piece does: the linker judges the last
        // retract against stock from before the operation too.
        if let Some([at, across, _]) = motion.at {
            motion.push(at, across, safe, MoveKind::Lead)?;
        }
        motion.split();
        if motion.pieces.is_empty() {
            return Err(Self::error(
                ctx,
                PlanErrorKind::NoMaterialRemaining,
                "No stock stands above the part in this band; there is nothing to rough.",
            ));
        }
        Ok(motion
            .pieces
            .into_iter()
            .enumerate()
            .map(|(index, samples)| {
                let mut info = PassInfo::cut(index as u32, self.bottom_level);
                info.prepared_entry = true;
                Pass::Poses { info, samples }
            })
            .collect())
    }
}

impl Pattern for RotaryLevels {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Err(Self::error(
            ctx,
            PlanErrorKind::InvalidInput,
            "Rotary roughing needs the part to lay out its strokes.",
        ))
    }

    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        _scheduling: Option<chipwise_camcore::pattern::SchedulingConstraints>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        Some(self.poses(ctx, job, env))
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/rotary-levels");
        for value in [
            self.axial[0],
            self.axial[1],
            self.start_arc,
            self.top_level,
            self.bottom_level,
            self.stepdown,
            self.stepover,
            self.ramp_angle,
            match self.passes {
                Passes::Along => 0.0,
                Passes::Around => 1.0,
            },
        ] {
            h.write_f64(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_contact::{ContactFeature, LocateContact, LocatedSample};
    use chipwise_cutter::SegmentRole;
    use chipwise_geom::glam::{DQuat, DVec3};

    const STEP: [[f64; 2]; 4] = [[0.0, 1.0], [4.0, 1.0], [4.0, 3.0], [10.0, 3.0]];

    #[test]
    fn the_upper_path_follows_the_higher_of_profile_and_line() {
        // A level below the low side follows the profile.
        assert_eq!(upper(&STEP, [0.0, 0.0], [10.0, 0.0]), STEP.to_vec());
        // A level between the sides replaces the low side only.
        assert_eq!(
            upper(&STEP, [0.0, 2.0], [10.0, 2.0]),
            vec![[0.0, 2.0], [4.0, 2.0], [4.0, 3.0], [10.0, 3.0]]
        );
        // A falling line crosses the high side where the two meet, and the
        // path runs the way it was asked.
        let ramp = upper(&STEP, [10.0, 5.0], [0.0, 0.0]);
        assert_eq!(ramp.first(), Some(&[10.0, 5.0]));
        assert_eq!(ramp.last(), Some(&[0.0, 1.0]));
        assert!(ramp.contains(&[6.0, 3.0]), "{ramp:?}");
        assert!(ramp.windows(2).all(|pair| pair[0][0] >= pair[1][0]));
    }

    /// A Ø46 bar with the chart at its surface, and a cut with plunges and
    /// ramps at one slower feed, as rotary roughing gives them.
    const REFERENCE: f64 = 23.0;
    const FEEDS: MoveFeeds = MoveFeeds {
        cut: 748.59,
        lead: 748.59,
        plunge: 160.38,
        ramp: 160.38,
        link: 748.59,
        retract: 748.59,
        rapid: None,
    };

    /// Feed along the tool axis of a move at one arc.
    fn down_the_axis(from: [f64; 3], to: [f64; 3], feed: f64) -> f64 {
        let descent = from[2] - to[2];
        feed * descent / chipwise_trig::hypot(descent, to[0] - from[0])
    }

    #[test]
    fn a_descent_down_the_tool_axis_is_a_plunge() {
        // From radius 22 to 18 at one axial position and arc.
        let (top, bottom) = ([28.5, 0.0, -1.0], [28.5, 0.0, -5.0]);
        let plunge = (MoveKind::Plunge, FEEDS.plunge);
        assert_eq!(fed(&FEEDS, REFERENCE, MoveKind::Cut, top, bottom), plunge);
        assert_eq!(fed(&FEEDS, REFERENCE, MoveKind::Ramp, top, bottom), plunge);
        // Up the same wall a cut keeps its feed.
        assert_eq!(
            fed(&FEEDS, REFERENCE, MoveKind::Cut, bottom, top),
            (MoveKind::Cut, FEEDS.cut)
        );
        // A lead is held clear above the stock and keeps its feed.
        assert_eq!(
            fed(&FEEDS, REFERENCE, MoveKind::Lead, top, bottom),
            (MoveKind::Lead, FEEDS.lead)
        );
    }

    #[test]
    fn a_steep_descent_goes_down_the_axis_at_the_plunge_feed() {
        for sideways in [1e-4, 0.1, 1.0, 2.0] {
            let (from, to) = ([28.5, 0.0, -1.0], [28.5 + sideways, 0.0, -5.0]);
            let (kind, feed) = fed(&FEEDS, REFERENCE, MoveKind::Cut, from, to);
            assert_eq!(kind, MoveKind::Cut);
            assert!(feed < FEEDS.cut, "{sideways}: {feed}");
            let along = down_the_axis(from, to, feed);
            assert!((along - FEEDS.plunge).abs() < 1e-9, "{sideways}: {along}");
        }
    }

    #[test]
    fn moves_across_or_up_the_axis_keep_their_feed() {
        let from = [10.0, 0.0, -1.0];
        // Along the axis, rising along it, straight up, and around the axis
        // at one level.
        for to in [
            [30.0, 0.0, -1.0],
            [30.0, 0.0, 2.0],
            [10.0, 0.0, 3.0],
            [10.0, 5.0, -1.0],
        ] {
            assert_eq!(
                fed(&FEEDS, REFERENCE, MoveKind::Cut, from, to),
                (MoveKind::Cut, FEEDS.cut),
                "{to:?}"
            );
        }
    }

    #[test]
    fn the_cut_feed_holds_down_to_the_slope_at_which_it_meets_the_plunge_feed() {
        let steepest = chipwise_trig::asin(FEEDS.plunge / FEEDS.cut);
        let cut = |angle: f64| {
            let to = [10.0 + 4.0 / chipwise_trig::tan(angle), 0.0, -5.0];
            fed(&FEEDS, REFERENCE, MoveKind::Cut, [10.0, 0.0, -1.0], to)
        };
        assert_eq!(cut(steepest - 1e-3), (MoveKind::Cut, FEEDS.cut));
        let (kind, feed) = cut(steepest + 1e-3);
        assert_eq!(kind, MoveKind::Cut);
        assert!(feed < FEEDS.cut);
        assert!((feed * chipwise_trig::sin(steepest + 1e-3) - FEEDS.plunge).abs() < 1e-9);
        // Going down while turning about the axis: 3 mm around at the lower
        // radius of 18 and 4 mm down is 5 mm of travel.
        let (kind, feed) = fed(
            &FEEDS,
            REFERENCE,
            MoveKind::Cut,
            [10.0, 0.0, -1.0],
            [10.0, 3.0 * REFERENCE / 18.0, -5.0],
        );
        assert_eq!(kind, MoveKind::Cut);
        assert!((feed - FEEDS.plunge * 5.0 / 4.0).abs() < 1e-9, "{feed}");
    }

    #[test]
    fn a_ramp_keeps_its_own_feed_unless_it_goes_down_the_axis_faster_than_a_plunge() {
        let feeds = MoveFeeds {
            cut: 1000.0,
            ramp: 200.0,
            plunge: 100.0,
            ..FEEDS
        };
        let from = [10.0, 0.0, -1.0];
        // At a 5° ramp angle, 17 mm/min down the axis.
        let shallow = [
            10.0 + 1.0 / chipwise_trig::tan(5.0_f64.to_radians()),
            0.0,
            -2.0,
        ];
        assert_eq!(
            fed(&feeds, REFERENCE, MoveKind::Ramp, from, shallow),
            (MoveKind::Ramp, 200.0)
        );
        // Down a 45° face of the part, slowed to the plunge feed along it.
        let (kind, feed) = fed(&feeds, REFERENCE, MoveKind::Ramp, from, [12.0, 0.0, -3.0]);
        assert_eq!(kind, MoveKind::Ramp);
        assert!((feed - 100.0 * 2.0_f64.sqrt()).abs() < 1e-9, "{feed}");
    }

    #[test]
    fn a_path_down_a_wall_plunges_the_wall_and_cuts_the_floors() {
        let path = |from: [f64; 2], to: [f64; 2], kind: MoveKind| -> Vec<(MoveKind, f64)> {
            upper(&STEP, from, to)
                .windows(2)
                .map(|pair| {
                    let place = |[u, level]: [f64; 2]| [u, 0.0, level];
                    fed(&FEEDS, REFERENCE, kind, place(pair[0]), place(pair[1]))
                })
                .collect()
        };
        let (cut, plunge) = ((MoveKind::Cut, FEEDS.cut), (MoveKind::Plunge, FEEDS.plunge));
        // Down the step at 4, and up it the other way.
        assert_eq!(
            path([10.0, 0.0], [0.0, 0.0], MoveKind::Cut),
            vec![cut, plunge, cut]
        );
        assert_eq!(
            path([0.0, 0.0], [10.0, 0.0], MoveKind::Cut),
            vec![cut, cut, cut]
        );
        // A ramp that meets the step goes down its face as a plunge and keeps
        // the ramp feed elsewhere.
        let ramp = (MoveKind::Ramp, FEEDS.ramp);
        assert_eq!(
            path([10.0, 5.0], [0.0, 0.0], MoveKind::Ramp),
            vec![ramp, ramp, plunge, ramp, ramp]
        );
    }

    #[test]
    fn the_uncut_range_spans_everything_below_the_level() {
        assert_eq!(below(&STEP, 0.5), None);
        assert_eq!(below(&STEP, 2.0), Some([0.0, 4.0]));
        assert_eq!(below(&STEP, 4.0), Some([0.0, 10.0]));
        let slope = [[0.0, 0.0], [10.0, 10.0]];
        assert_eq!(below(&slope, 2.5), Some([0.0, 2.5]));
    }

    #[test]
    fn a_path_that_ends_on_a_wall_keeps_to_the_floor_beside_it() {
        // Up to the foot of the rising step at 4 and back, not on a slant
        // from its top.
        assert_eq!(
            upper(&STEP, [0.0, 0.0], [4.0, 0.0]),
            vec![[0.0, 1.0], [4.0, 1.0]]
        );
        assert_eq!(
            upper(&STEP, [4.0, 0.0], [0.0, 0.0]),
            vec![[4.0, 1.0], [0.0, 1.0]]
        );
        // From the step the other way the top is the floor beside it.
        assert_eq!(
            upper(&STEP, [4.0, 0.0], [10.0, 0.0]),
            vec![[4.0, 3.0], [10.0, 3.0]]
        );
        // A falling step at 6, from either side.
        let fall = [[0.0, 3.0], [6.0, 3.0], [6.0, 1.0], [10.0, 1.0]];
        assert_eq!(
            upper(&fall, [10.0, 0.0], [6.0, 0.0]),
            vec![[10.0, 1.0], [6.0, 1.0]]
        );
        assert_eq!(
            upper(&fall, [0.0, 0.0], [6.0, 0.0]),
            vec![[0.0, 3.0], [6.0, 3.0]]
        );
        // A ramp down onto the foot meets the floor there, as a located
        // height, and the descent is a ramp, not a plunge from the top.
        let ramp = upper(&fall, [10.0, 1.5], [6.0, 0.5]);
        assert_eq!(ramp.last(), Some(&[6.0, 1.0]));
        assert!(ramp.iter().all(|[_, z]| *z <= 1.5), "{ramp:?}");
        // Controls: a place on the wall alone is its top; a range short of
        // the wall or a line above it is unchanged.
        assert_eq!(upper(&STEP, [4.0, 0.0], [4.0, 0.0]), vec![[4.0, 3.0]]);
        assert_eq!(
            upper(&STEP, [0.0, 0.0], [3.5, 0.0]),
            vec![[0.0, 1.0], [3.5, 1.0]]
        );
        assert_eq!(
            upper(&STEP, [0.0, 5.0], [4.0, 5.0]),
            vec![[0.0, 5.0], [4.0, 5.0]]
        );
    }

    #[test]
    fn settling_keeps_round_figures_and_every_step_of_precision() {
        for value in [-0.74, 1.4, -0.8, 0.05, 23.0, -1234.5678] {
            assert_eq!(settled(value), value);
            // Rounding errors of any mounting settle back onto it.
            for ulps in [1, 64, 4096] {
                let off = f64::EPSILON * value.abs().max(1.0) * f64::from(ulps);
                assert_eq!(settled(value + off), value, "{value} + {ulps} ulps");
                assert_eq!(settled(value - off), value, "{value} - {ulps} ulps");
            }
            // A change of a step or more is kept: within half a step either
            // side is the value, beyond it is the next step.
            assert_eq!(settled(value + 0.4 * SAME_PLACE_MM), value);
            assert!(settled(value + 0.6 * SAME_PLACE_MM) > value);
            assert!(settled(value - 0.6 * SAME_PLACE_MM) < value);
        }
        assert_eq!(settled(f64::NEG_INFINITY), f64::NEG_INFINITY);
    }

    /// A bar of revolution as the chart level of a flat tool's tip over a
    /// stroke's bottom level, by axial position.
    struct Bar {
        reference: f64,
        axial: [f64; 2],
        bottom: f64,
        /// Samples at this many even steps along the stroke.
        samples: u32,
        height: fn(f64) -> f64,
        /// Whether a wall stands across the stroke.
        wall: bool,
    }

    /// The Ø6 bar of the rotary matrix: a step up at -0.875 onto a round
    /// of the allowance's radius, between flats 0.4 apart.
    fn rising(u: f64) -> f64 {
        let (low, high, round) = (-0.74, -0.34, 0.05);
        if u < -0.875 {
            low
        } else if u < -0.875 + round {
            let x = -0.875 + round - u;
            high - round + (round * round - x * x).max(0.0).sqrt()
        } else {
            high
        }
    }

    /// A Ø46 bar falling 3 mm down a 60° chamfer, with no wall.
    fn chamfered(u: f64) -> f64 {
        let (high, low) = (-1.0, -4.0);
        let start = 2.5;
        let run = (high - low) / chipwise_trig::tan(60.0_f64.to_radians());
        if u < start {
            high
        } else if u < start + run {
            high - (u - start) * (high - low) / run
        } else {
            low
        }
    }

    const MATRIX: Bar = Bar {
        reference: 3.0,
        axial: [-1.4, 1.4],
        bottom: -0.8,
        samples: 64,
        height: rising,
        wall: true,
    };

    const LARGE: Bar = Bar {
        reference: REFERENCE,
        axial: [-17.0, 21.0],
        bottom: -5.0,
        samples: 512,
        height: chamfered,
        wall: false,
    };

    /// One stroke of `bar` at `arc`, located as the locator does with the
    /// bar mounted by `turn` and then `shift`: each position and height is
    /// measured between mounted points, so its last bits move with the
    /// mounting. `raise` lifts the whole bar.
    fn located(bar: &Bar, arc: f64, (turn, shift): (DQuat, DVec3), raise: f64) -> AdaptivePath {
        let angle = arc / bar.reference;
        let outward = DVec3::new(0.0, chipwise_trig::cos(angle), chipwise_trig::sin(angle));
        let mount =
            |u: f64, level: f64| turn * (DVec3::X * u + outward * (bar.reference + level)) + shift;
        let axis = Unit3::new(turn * outward).unwrap();
        let [first, last] = bar.axial;
        let (start, end) = (mount(first, bar.bottom), mount(last, bar.bottom));
        let length = start.distance(end);
        let fraction = |index: u32| f64::from(index) / f64::from(bar.samples);
        let place = |index: u32| first + (last - first) * fraction(index);
        let samples = (0..=bar.samples)
            .map(|index| {
                let s = length * fraction(index);
                let u = place(index);
                let guide = start.lerp(end, s / length);
                let tip = mount(u, (bar.height)(u) + raise);
                let contact = LocateContact {
                    t: (tip - guide).dot(axis.get()),
                    tip,
                    touched: true,
                    triangle: None,
                    feature: ContactFeature::Facet,
                    cc_point: tip,
                    cc_normal: None,
                    tool_normal: None,
                    band_index: None,
                    role: SegmentRole::Cutting,
                };
                LocatedSample { s, axis, contact }
            })
            .collect::<Vec<_>>();
        // A jump far steeper than any face of the bar is a wall, bracketed
        // between two samples without a certificate.
        let intervals = (0..bar.samples)
            .map(|index| {
                let (u, next) = (place(index), place(index + 1));
                if ((bar.height)(next) - (bar.height)(u)).abs() > 3.0 * (next - u) {
                    AdaptiveInterval::Transition
                } else {
                    AdaptiveInterval::Certified { bound_mm: 0.0 }
                }
            })
            .collect();
        AdaptivePath {
            samples,
            intervals,
            ..AdaptivePath::default()
        }
    }

    /// Mountings materially different from the bar's own: clocked about
    /// its axis, its axes permuted, and turned about no axis of it and
    /// shifted.
    fn mountings() -> [(DQuat, DVec3); 4] {
        [
            (DQuat::IDENTITY, DVec3::ZERO),
            (
                DQuat::from_axis_angle(DVec3::X, 50.0_f64.to_radians()),
                DVec3::ZERO,
            ),
            (
                DQuat::from_axis_angle(DVec3::ONE.normalize(), std::f64::consts::TAU / 3.0),
                DVec3::ZERO,
            ),
            (
                DQuat::from_axis_angle(DVec3::new(1.0, 2.0, 3.0).normalize(), 0.7),
                DVec3::new(12.5, -7.25, 3.0),
            ),
        ]
    }

    /// The feeds of ramps over the bar from the top of the band at either
    /// end down to the bottom at the other.
    fn ramp_feeds(bar: &Bar, profile: &[[f64; 2]]) -> Vec<(MoveKind, f64)> {
        let feeds = MoveFeeds {
            cut: 240.0,
            ramp: 120.0,
            plunge: 80.0,
            ..FEEDS
        };
        let [first, last] = bar.axial;
        let place = |[u, level]: [f64; 2]| [u, 0.0, level];
        let mut each = Vec::new();
        for (from, to) in [(last, first), (first, last)] {
            let corners = upper(profile, [from, 0.0], [to, bar.bottom]);
            each.extend(corners.windows(2).map(|pair| {
                fed(
                    &feeds,
                    bar.reference,
                    MoveKind::Ramp,
                    place(pair[0]),
                    place(pair[1]),
                )
            }));
        }
        each
    }

    #[test]
    fn roughing_frame_reads_a_bar_the_same_however_it_is_mounted() {
        for bar in [MATRIX, LARGE] {
            let [first, last] = bar.axial;
            let period = std::f64::consts::TAU * bar.reference;
            let read = |arc: f64, mounting, raise| {
                profile(&located(&bar, arc, mounting, raise), first, 1.0, bar.bottom).unwrap()
            };
            let own = read(0.0, mountings()[0], 0.0);
            assert_eq!(own.first().map(|p| p[0]), Some(first));
            assert_eq!(own.last().map(|p| p[0]), Some(last));
            // A wall across the stroke is at one place.
            let walls = own.windows(2).filter(|pair| pair[0][0] == pair[1][0]);
            assert_eq!(walls.count(), usize::from(bar.wall), "{own:?}");
            let feeds = ramp_feeds(&bar, &own);
            // The steep part of the bar slows the ramp below its feed to
            // keep to the plunge feed down the tool axis; elsewhere it keeps
            // its feed.
            let limited = feeds.iter().filter(|(_, feed)| *feed < 120.0).count();
            assert!(limited > 0, "{feeds:?}");
            assert!(feeds.iter().any(|(_, feed)| *feed == 120.0), "{feeds:?}");
            let as_located = |path: &AdaptivePath| -> Vec<[f64; 2]> {
                path.samples
                    .iter()
                    .map(|sample| [first + sample.s, bar.bottom + sample.contact.t])
                    .collect()
            };
            let unsettled = as_located(&located(&bar, 0.0, mountings()[0], 0.0));
            let mut departs = 0;
            for mounting in mountings() {
                // Every stroke around the bar, mounted any way, reads as the
                // first does, and so does every feed worked out from it.
                for arc in [0.0, 0.3 * period, 0.61 * period] {
                    let path = located(&bar, arc, mounting, 0.0);
                    let reading = profile(&path, first, 1.0, bar.bottom).unwrap();
                    assert_eq!(reading, own, "{arc} {mounting:?}");
                    assert_eq!(ramp_feeds(&bar, &reading), feeds);
                    departs += usize::from(as_located(&path) != unsettled);
                }
            }
            // Control: the mountings and arcs do move the last bits of what
            // is located, which unsettled would read as other work.
            assert!(departs >= 6, "{departs} readings moved");
            // Control: the bar lifted by a few steps of the precision is
            // other work, and reads so however it is mounted.
            for mounting in mountings() {
                let lifted = read(0.0, mounting, 3.0 * SAME_PLACE_MM);
                assert_ne!(lifted, own, "{mounting:?}");
                assert_eq!(lifted, read(0.0, mountings()[0], 3.0 * SAME_PLACE_MM));
                assert!(lifted.iter().zip(&own).all(|(a, b)| a[1] > b[1]));
            }
        }
    }

    #[test]
    fn roughing_frame_rejects_missing_or_invalid_interior_samples() {
        let mut path = located(&LARGE, 0.0, mountings()[0], 0.0);
        let check = |p: &AdaptivePath| profile(p, LARGE.axial[0], 1.0, LARGE.bottom);
        assert!(check(&path).is_ok());
        path.samples[3].contact.t = f64::NAN;
        assert!(check(&path).is_err());
        assert!(check(&AdaptivePath::default()).is_err());
    }

    #[test]
    fn roughing_frame_expands_the_uncertified_wall_in_either_direction() {
        for rising in [true, false] {
            let mut path = located(&LARGE, 0.0, mountings()[0], 0.);
            path.samples.truncate(4);
            path.intervals = vec![
                AdaptiveInterval::Certified { bound_mm: 0. },
                AdaptiveInterval::Transition,
                AdaptiveInterval::Certified { bound_mm: 0. },
            ];
            for (i, sample) in path.samples.iter_mut().enumerate() {
                sample.s = i as f64 + if rising { -0.49 } else { 0.49 } * SAME_PLACE_MM;
                sample.contact.t = if (i >= 2) == rising { 2. } else { 0. };
            }
            let result = profile(&path, 0., 1., 0.).unwrap();
            for sample in &path.samples[1..3] {
                assert!(height(&result, sample.s) >= 2., "{result:?}");
            }
        }
    }
}
