//! Rows of a rotary finish placed from the cutter's own profile.
//!
//! The layout never asks what kind of tool it has. It asks the profile how
//! much a pair of neighbouring rows leaves standing between them, from the
//! profile's lowest height at each distance from its axis and where the
//! reach map says the tip sits, and places each row as far from the last
//! as the ridge limit allows. A flat end mill on a round gets steps near
//! its width; a ball mill gets the small steps its tip needs.

use chipwise_cutter::Profile;

use crate::reach::ReachMap;

/// Points across a pair of rows at which the ridge is measured.
const RIDGE_SAMPLES: usize = 24;
/// Points along and across the tool at which a leaning underside is found.
const LEAN_SAMPLES: usize = 64;
/// Lean around the axis below which a contact is taken as square to the
/// surface: the lean a flat bottom sees at the corners of a round's facets.
const FACET_LEAN_RAD: f64 = 0.03;
/// Leans of the surface are rounded to this, in radians, to reuse undersides.
const LEAN_STEP_RAD: f64 = 0.01;
/// How far past the ridge limit the swept check must find a gap before it
/// is split.
const SPLIT_OVER: f64 = 2.5;
/// The share of a gap's ridge its halves must stay under for the split to
/// be worth a row.
const SPLIT_GAIN: f64 = 0.5;
/// Passes of splitting gaps whose swept check leaves too much.
const REFINE_PASSES: usize = 6;
/// Positions between two rows at which the swept check looks.
const RIDGE_CHECKS: usize = 8;
/// Every this many columns are checked around the axis.
const CHECK_COLUMN_STRIDE: usize = 2;
/// Fixed-point steps finding where the tool's underside crosses a ray.
const SWEEP_ITERATIONS: usize = 6;
/// Bisection steps when placing the next row.
const STEP_BISECTIONS: usize = 16;
/// Most rows one finish may hold.
pub const MAX_ROWS: usize = 20_000;

/// The lowest height of a cutter profile at each distance from its axis, as
/// `[radius, height]` corners by increasing radius.
#[derive(Debug, Clone, PartialEq)]
pub struct Bottom(Vec<[f64; 2]>);

impl Bottom {
    /// The underside of a profile, from its tessellated meridian.
    pub fn of(profile: &Profile) -> Result<Self, String> {
        let points = profile
            .to_polyline(1e-4)
            .map_err(|error| error.to_string())?;
        let mut corners: Vec<[f64; 2]> = Vec::new();
        let mut widest = 0.0_f64;
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if b.r <= widest {
                continue;
            }
            // Where this segment first passes the widest radius so far.
            let from = if a.r >= widest || b.r == a.r {
                [a.r.max(widest), a.z]
            } else {
                let t = (widest - a.r) / (b.r - a.r);
                [widest, a.z + (b.z - a.z) * t]
            };
            if corners.last() != Some(&from) {
                corners.push(from);
            }
            corners.push([b.r, b.z]);
            widest = b.r;
        }
        if corners.is_empty() {
            return Err("The cutter profile has no width.".into());
        }
        Ok(Self(corners))
    }

    /// The widest radius of the underside.
    pub fn radius(&self) -> f64 {
        self.0.last().map_or(0.0, |corner| corner[0])
    }

    /// The profile's lowest height at a distance from its axis, or `None`
    /// beyond its widest radius.
    pub fn at(&self, radius: f64) -> Option<f64> {
        let radius = radius.abs();
        let after = self.0.partition_point(|corner| corner[0] < radius);
        let [r1, z1] = *self.0.get(after)?;
        Some(match after.checked_sub(1).map(|before| self.0[before]) {
            Some([r0, z0]) if r1 > r0 => z0 + (z1 - z0) * (radius - r0) / (r1 - r0),
            _ => z1,
        })
    }

    /// The underside a tool held square to the axis presents along the axis
    /// to a surface leaning around the axis by `tilt` radians: at each
    /// distance along the axis from the tool's centre, the lowest point
    /// across the tool, measured along the surface's normal, from where it
    /// touches. A flat bottom leaning on a plane meets it with its rim, so
    /// it presents an ellipse as high as its radius times the lean.
    pub fn leaning(&self, tilt: f64) -> Self {
        if tilt <= 0.0 {
            return self.clone();
        }
        let (sin, cos) = chipwise_trig::sin_cos(tilt);
        let radius = self.radius();
        let lowest = |along: f64| {
            let across = (radius * radius - along * along).max(0.0).sqrt();
            (0..=LEAN_SAMPLES)
                .filter_map(|index| {
                    let t = -across + 2.0 * across * index as f64 / LEAN_SAMPLES as f64;
                    // Rounding can put the rim a hair past the radius.
                    let z = self.at(chipwise_trig::hypot(along, t).min(radius))?;
                    Some(z * cos - t * sin)
                })
                .fold(f64::INFINITY, f64::min)
        };
        let touch = lowest(0.0);
        Self(
            (0..=LEAN_SAMPLES)
                .map(|index| {
                    let along = radius * index as f64 / LEAN_SAMPLES as f64;
                    [along, lowest(along) - touch]
                })
                .collect(),
        )
    }

    /// The ridge two rows a step apart leave between them, in millimetres,
    /// with their tips at the two heights. Between the rows the surface is
    /// taken as the straight line between the tips. A gap the profile does
    /// not cover is infinite.
    pub fn ridge(&self, heights: [f64; 2], step: f64) -> f64 {
        self.ridge_along(step, |at| {
            heights[0] + (heights[1] - heights[0]) * at / step
        })
    }

    /// The ridge two rows a step apart leave between them, with the tip's
    /// reach at each position from the first row given by `height`: the
    /// rows' tips sit at its two ends, and in between it is the lowest the
    /// tool could get, so a step down between the rows counts as standing
    /// stock where the rows cannot reach it.
    pub fn ridge_along(&self, step: f64, height: impl Fn(f64) -> f64) -> f64 {
        let heights = [height(0.0), height(step)];
        let mut ridge = 0.0_f64;
        for index in 0..=RIDGE_SAMPLES {
            let at = step * index as f64 / RIDGE_SAMPLES as f64;
            let low = [
                self.at(at).map(|z| heights[0] + z),
                self.at(step - at).map(|z| heights[1] + z),
            ];
            let top = match low {
                [Some(a), Some(b)] => a.min(b),
                [Some(a), None] => a,
                [None, Some(b)] => b,
                [None, None] => return f64::INFINITY,
            };
            ridge = ridge.max(top - height(at));
        }
        ridge
    }

    /// The largest step from `steps` whose ridge stays within the limit,
    /// given the tip height at a step from here.
    pub fn step(&self, limit: f64, [least, most]: [f64; 2], height: impl Fn(f64) -> f64) -> f64 {
        let fits = |step: f64| self.ridge_along(step, &height) <= limit;
        if fits(most) {
            return most;
        }
        if !fits(least) {
            return least;
        }
        let (mut low, mut high) = (least, most);
        for _ in 0..STEP_BISECTIONS {
            let middle = 0.5 * (low + high);
            if fits(middle) {
                low = middle;
            } else {
                high = middle;
            }
        }
        low
    }
}

/// Positions of rows along the axis over `[first, last]`, each as far from
/// the one before as the ridge limit allows wherever the tool sits on one
/// of `faces`, between the smallest and largest step.
pub fn place_rows(
    map: &ReachMap,
    bottom: &Bottom,
    faces: &[u32],
    [first, last]: [f64; 2],
    ridge: f64,
    [least, most]: [f64; 2],
) -> Result<Vec<f64>, String> {
    if !(ridge > 0.0 && least > 0.0 && least <= most && first < last) {
        return Err("Give a positive ridge limit, positive steps and a band.".into());
    }
    let pitch = (map.axial[1] - map.axial[0]) / (map.rows - 1).max(1) as f64;
    let row_at = |along: f64| ((along - map.axial[0]) / pitch).clamp(0.0, (map.rows - 1) as f64);
    let height = |column: usize, along: f64| {
        let at = row_at(along);
        let row = (at.floor() as usize).min(map.rows.saturating_sub(2));
        let t = at - row as f64;
        let [a, b] = [
            map.at(row, column),
            map.at((row + 1).min(map.rows - 1), column),
        ];
        a.radius + (b.radius - a.radius) * t
    };
    // The steepest lean around the axis over the step ahead.
    let lean = |column: usize, along: f64| {
        let [from, to] = [row_at(along).floor(), row_at(along + most).ceil()];
        ((from as usize..=to as usize)
            .map(|row| map.at(row, column).tilt)
            .fold(0.0, f64::max)
            // A round's facets lean a little at their corners; that is the
            // mesh, not the surface.
            - FACET_LEAN_RAD)
            .max(0.0)
    };
    let mut leaning = std::collections::HashMap::new();
    let wanted = |column: usize, along: f64| {
        map.at(row_at(along).round() as usize, column)
            .face
            .is_some_and(|face| faces.contains(&face))
    };
    let mut rows = vec![first];
    let mut at = first;
    while at < last {
        if rows.len() > MAX_ROWS {
            return Err(format!(
                "This tool needs more than {MAX_ROWS} rows for a {ridge:.3} mm ridge"
            ));
        }
        let mut step = most;
        for column in (0..map.columns).filter(|&column| wanted(column, at)) {
            let key = (lean(column, at) / LEAN_STEP_RAD).ceil() as u32;
            let under = leaning
                .entry(key)
                .or_insert_with(|| bottom.leaning(f64::from(key) * LEAN_STEP_RAD));
            step = step.min(under.step(ridge, [least, most], |ahead| height(column, at + ahead)));
        }
        at += step;
        // A sliver of a row at the end joins the last step.
        if last - at < 0.25 * least {
            at = last;
        }
        rows.push(at.min(last));
    }
    // Check each gap against the tool swept around the axis, held radial,
    // at the tips the map gives, and split a gap that leaves more than the
    // limit standing anywhere between its rows. This needs no surface
    // normal, so it holds where the lean estimate does not, as for a flat
    // on an eccentric round.
    // The most a gap's rows leave standing between them, against a row at
    // each place in between.
    let worst = |from: f64, to: f64| {
        (1..RIDGE_CHECKS)
            .map(|sample| from + (to - from) * sample as f64 / RIDGE_CHECKS as f64)
            .flat_map(|along| {
                (0..map.columns)
                    .step_by(CHECK_COLUMN_STRIDE)
                    .filter(move |&column| wanted(column, from) || wanted(column, along))
                    .map(move |column| (column, along))
            })
            .map(|(column, along)| {
                swept_reach(map, bottom, column, along, &[from, to], &height)
                    - swept_reach(map, bottom, column, along, &[along], &height)
            })
            .fold(0.0, f64::max)
    };
    for _ in 0..REFINE_PASSES {
        let mut split = Vec::new();
        for (index, pair) in rows.windows(2).enumerate() {
            let [from, to] = [pair[0], pair[1]];
            if to - from <= 2.0 * least {
                continue;
            }
            // Splitting a gap quarters a ridge between rounds, so only one
            // well past the limit is split, and only where a row between
            // does take most of it away: a ridge no row placement reaches,
            // such as stock beside a wall, stays.
            let before = worst(from, to);
            if before <= SPLIT_OVER * ridge {
                continue;
            }
            let middle = 0.5 * (from + to);
            if worst(from, middle).max(worst(middle, to)) < SPLIT_GAIN * before {
                split.push(index + 1);
            }
        }
        if split.is_empty() || rows.len() + split.len() > MAX_ROWS {
            break;
        }
        for index in split.into_iter().rev() {
            let middle = 0.5 * (rows[index - 1] + rows[index]);
            rows.insert(index, middle);
        }
    }
    Ok(rows)
}

/// The nearest to the axis the tool, held radial and turned through the
/// columns about `column`, cuts at `column` and `along` from rows at
/// `rows`, its tip at the map's reach there.
fn swept_reach(
    map: &ReachMap,
    bottom: &Bottom,
    column: usize,
    along: f64,
    rows: &[f64],
    height: &impl Fn(usize, f64) -> f64,
) -> f64 {
    let radius = bottom.radius();
    let pitch = std::f64::consts::TAU / map.columns as f64;
    let mut deepest = f64::INFINITY;
    for &row in rows {
        let offset = along - row;
        if offset.abs() > radius {
            continue;
        }
        let tip = height(column, row);
        // Columns whose tool can reach across to this one.
        let reach = (radius / tip.max(radius)).min(1.0);
        let window = (chipwise_trig::asin(reach) / pitch).ceil() as isize;
        for turn in -window..=window {
            let other = (column as isize + turn).rem_euclid(map.columns as isize) as usize;
            let (sin, cos) = chipwise_trig::sin_cos(turn as f64 * pitch);
            if cos <= 0.0 {
                continue;
            }
            let tip = height(other, row);
            // The point on this column's ray the tool's underside reaches:
            // its height along the tool above the tip matches the profile's
            // underside at its distance from the tool's axis.
            let mut ray = tip / cos;
            let mut inside = true;
            for _ in 0..SWEEP_ITERATIONS {
                let across = chipwise_trig::hypot(offset, ray * sin);
                let Some(lift) = bottom
                    .at(across.min(radius + 1e-12))
                    .filter(|_| across <= radius)
                else {
                    inside = false;
                    break;
                };
                ray = (tip + lift) / cos;
            }
            if inside {
                deepest = deepest.min(ray);
            }
        }
    }
    deepest
}

/// What a finish over placed rows will take, from the reach map alone,
/// before any toolpath is laid out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    /// Rows along the axis.
    pub rows: usize,
    /// Length of the cut around the rows, in millimetres.
    pub cut_mm: f64,
    /// Smallest and largest step between rows, in millimetres.
    pub steps: [f64; 2],
}

/// The length of cut over `rows`, each a turn (or `sweep` radians of one)
/// at the mean distance of the tool's tip from the axis there.
pub fn estimate(map: &ReachMap, rows: &[f64], sweep: Option<f64>) -> Estimate {
    let pitch = (map.axial[1] - map.axial[0]) / (map.rows - 1).max(1) as f64;
    let turn = sweep.unwrap_or(std::f64::consts::TAU);
    let cut_mm = rows
        .iter()
        .map(|&along| {
            let row =
                (((along - map.axial[0]) / pitch).round().max(0.0) as usize).min(map.rows - 1);
            let mean = (0..map.columns)
                .map(|column| map.at(row, column).radius)
                .sum::<f64>()
                / map.columns as f64;
            turn * mean
        })
        .sum();
    let steps = rows
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .fold([f64::INFINITY, 0.0_f64], |[low, high], step| {
            [low.min(step), high.max(step)]
        });
    Estimate {
        rows: rows.len(),
        cut_mm,
        steps,
    }
}

#[cfg(test)]
mod tests {
    use chipwise_cutter::{Cutter, CutterShape};

    use super::*;
    use crate::reach::Reach;

    fn bottom(shape: CutterShape) -> Bottom {
        Bottom::of(Cutter::new(shape, 12.0).unwrap().profile()).unwrap()
    }

    /// A map whose tip sits at one height on one face everywhere.
    fn level_map(axial: [f64; 2], rows: usize) -> ReachMap {
        let reach = Reach {
            radius: 6.0,
            face: Some(0),
            inside: true,
            cutting: true,
            tilt: 0.0,
        };
        ReachMap {
            axial,
            rows,
            columns: 8,
            cells: vec![reach; rows * 8],
            flat_contact_faces: Default::default(),
        }
    }

    #[test]
    fn the_ridge_follows_the_profile_not_the_tool_kind() {
        let ball = bottom(CutterShape::Ball { diameter: 3.0 });
        let flat = bottom(CutterShape::Flat { diameter: 6.0 });
        let bull = bottom(CutterShape::Bull {
            diameter: 6.0,
            corner_radius: 1.0,
        });
        // A ball leaves the chord's sagitta between two rows on a level.
        let sagitta =
            |radius: f64, step: f64| radius - (radius * radius - step * step / 4.0).sqrt();
        for step in [0.2, 0.36, 1.0] {
            assert!((ball.ridge([0.0, 0.0], step) - sagitta(1.5, step)).abs() < 1e-4);
        }
        // A flat leaves nothing while its rows overlap, and an open gap past
        // its width.
        assert!(flat.ridge([0.0, 0.0], 5.9) < 1e-9);
        assert!(flat.ridge([0.0, 0.0], 6.1).is_infinite());
        // A bull leaves nothing across its flat and its corner's sagitta
        // past it.
        assert!(bull.ridge([0.0, 0.0], 3.9) < 1e-9);
        assert!((bull.ridge([0.0, 0.0], 5.0) - sagitta(1.0, 1.0)).abs() < 5e-4);
    }

    /// A flat leaning on a plane meets it with its rim: along the axis it
    /// presents an ellipse as high as its radius times the lean's sine. A
    /// ball presents the same circle at any lean.
    #[test]
    fn a_leaning_flat_presents_an_ellipse_and_a_ball_a_circle() {
        let lean = 30f64.to_radians();
        let flat = bottom(CutterShape::Flat { diameter: 6.0 }).leaning(lean);
        for along in [0.5, 1.5, 2.7] {
            let ellipse =
                3.0 * chipwise_trig::sin(lean) * (1.0 - (1.0 - (along / 3.0_f64).powi(2)).sqrt());
            let got = flat.at(along).unwrap();
            assert!((got - ellipse).abs() < 0.01, "{along}: {got} vs {ellipse}");
        }
        // Near the rim the lean stays smooth: no sample falls off the edge.
        let steep = bottom(CutterShape::Flat { diameter: 6.0 }).leaning(1.27);
        assert!(steep.ridge([12.0, 12.0], 0.27) < 0.005);
        // Rows 5.4 mm apart leave over a millimetre between them.
        assert!(flat.ridge([0.0, 0.0], 5.4) > 0.8);
        let ball = bottom(CutterShape::Ball { diameter: 3.0 });
        for along in [0.3, 0.9] {
            let leaning = ball.leaning(lean).at(along).unwrap();
            assert!((leaning - ball.at(along).unwrap()).abs() < 0.005);
        }
    }

    /// The estimate is a turn at the tip's mean distance from the axis per
    /// row, or the sweep's share of one.
    #[test]
    fn the_estimate_is_a_turn_per_row_at_the_tips_distance() {
        let map = level_map([0.0, 30.0], 61);
        let full = estimate(&map, &[0.0, 10.0, 30.0], None);
        assert_eq!(full.rows, 3);
        assert!((full.cut_mm - 3.0 * std::f64::consts::TAU * 6.0).abs() < 1e-9);
        assert_eq!(full.steps, [10.0, 20.0]);
        let quarter = estimate(&map, &[0.0, 10.0], Some(0.5 * std::f64::consts::PI));
        assert!((quarter.cut_mm - std::f64::consts::PI * 6.0).abs() < 1e-9);
    }

    #[test]
    fn rows_are_as_far_apart_as_the_ridge_allows() {
        let map = level_map([0.0, 30.0], 61);
        let place = |shape, ridge| {
            place_rows(&map, &bottom(shape), &[0], [0.0, 30.0], ridge, [0.1, 5.4]).unwrap()
        };
        // A flat on a level takes the largest step.
        let flat = place(CutterShape::Flat { diameter: 6.0 }, 0.01);
        assert_eq!(flat.len(), 7);
        assert!(flat.windows(2).all(|pair| pair[1] - pair[0] <= 5.4 + 1e-12));
        // A ball takes the chord its ridge allows: 0.36 mm for 10.8 um.
        let ball = place(CutterShape::Ball { diameter: 3.0 }, 0.0108);
        let step = ball[1] - ball[0];
        assert!((step - 0.36).abs() < 0.005, "{step}");
        assert_eq!((ball[0], *ball.last().unwrap()), (0.0, 30.0));
        // Faces not being finished do not steer the step.
        let ignored = place_rows(
            &map,
            &bottom(CutterShape::Ball { diameter: 3.0 }),
            &[7],
            [0.0, 30.0],
            0.0108,
            [0.1, 5.4],
        )
        .unwrap();
        assert_eq!(ignored.len(), flat.len());
    }
}
