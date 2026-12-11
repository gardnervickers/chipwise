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

    /// The ridge two rows a step apart leave between them, in millimetres,
    /// with their tips at the two heights. Between the rows the surface is
    /// taken as the straight line between the tips. A gap the profile does
    /// not cover is infinite.
    pub fn ridge(&self, heights: [f64; 2], step: f64) -> f64 {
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
            let surface = heights[0] + (heights[1] - heights[0]) * at / step;
            ridge = ridge.max(top - surface);
        }
        ridge
    }

    /// The largest step from `steps` whose ridge stays within the limit,
    /// given the tip height at a step from here.
    pub fn step(&self, limit: f64, [least, most]: [f64; 2], height: impl Fn(f64) -> f64) -> f64 {
        let here = height(0.0);
        let fits = |step: f64| self.ridge([here, height(step)], step) <= limit;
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
        let step = (0..map.columns)
            .filter(|&column| wanted(column, at))
            .map(|column| bottom.step(ridge, [least, most], |step| height(column, at + step)))
            .fold(most, f64::min);
        at += step;
        // A sliver of a row at the end joins the last step.
        if last - at < 0.25 * least {
            at = last;
        }
        rows.push(at.min(last));
    }
    Ok(rows)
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
        };
        ReachMap {
            axial,
            rows,
            columns: 8,
            cells: vec![reach; rows * 8],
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
        let sagitta = |radius: f64, step: f64| radius - (radius * radius - step * step / 4.0).sqrt();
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
