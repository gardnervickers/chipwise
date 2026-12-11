//! Independent vertical comparison to the analytic design, in the top work frame.
//! This does not share the triangulation, dexel grid or the planner's contact solver.
use chipwise::verify::Simulation;
use serde_json::{Value, json};

type Point = [f64; 3];

// Lowest hemisphere at this XY along one linear tool-tip segment. In the
// plane of travel, minimize z(s) - sqrt(q² - s²) with s measured from
// the perpendicular foot and q the sphere's radius in that section.
pub(super) fn height([x, y]: [f64; 2], a: Point, b: Point, r: f64) -> f64 {
    let (dx, dy, dz) = (b[0] - a[0], b[1] - a[1], b[2] - a[2]);
    let (u, v) = (x - a[0], y - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 {
        if dz < 0.0 { 1.0 } else { 0.0 }
    } else {
        let cross = u * dy - v * dx;
        let q2 = r * r - cross * cross / l2;
        if q2 < 0.0 {
            return f64::INFINITY;
        }
        ((u * dx + v * dy) / l2 - dz * (q2 / (l2 * (l2 + dz * dz))).sqrt()).clamp(0.0, 1.0)
    };
    let h2 = r * r - (u - t * dx).powi(2) - (v - t * dy).powi(2);
    if h2 < 0.0 {
        f64::INFINITY
    } else {
        a[2] + t * dz + r - h2.sqrt()
    }
}

const N: usize = 100;
const CELL: f64 = 10.0 / N as f64;

fn sample(
    segments: &[(Point, Point)],
    r: f64,
    offset: f64,
    coupon: super::Coupon,
    top: f64,
) -> Value {
    let mut worst = (f64::NEG_INFINITY, [0.; 2]);
    let mut low = (f64::INFINITY, [0.; 2]);
    let mut excess = 0.;
    let mut missed = 0;
    for i in 0..N {
        let x = (i as f64 + offset) * CELL - 5.;
        for j in 0..N {
            let y = (j as f64 + offset) * CELL - 5.;
            let target = coupon.design(x, y).0;
            let mut z = top; // top of the tight rectangular blank
            for &(a, b) in segments {
                if x < a[0].min(b[0]) - r
                    || x > a[0].max(b[0]) + r
                    || y < a[1].min(b[1]) - r
                    || y > a[1].max(b[1]) + r
                {
                    continue;
                }
                z = z.min(height([x, y], a, b, r));
            }
            let d = z - target;
            if d > worst.0 {
                worst = (d, [x, y]);
            }
            if d < low.0 {
                low = (d, [x, y]);
            }
            excess += d.max(0.);
            if d > 0.05 {
                missed += 1;
            }
        }
    }
    json!({"offset_cells":offset,"max_excess_mm":worst.0.max(0.),"high_xy":worst.1,
      "max_gouge_mm":(-low.0).max(0.),"low_xy":low.1,"excess_mm3":excess*CELL*CELL,
      "area_over_50um_mm2":missed as f64*CELL*CELL})
}

pub fn measure(
    setup: &Simulation,
    r: f64,
    spacing: f64,
    trial: &super::Trial,
    top: f64,
) -> Result<Value, String> {
    let mut segments = Vec::new();
    for motion in &setup.motion().moves {
        if motion.is_non_cutting() || motion.tool.is_none() {
            continue;
        }
        let points = motion
            .samples_with_chord_tolerance(&*setup.replay().machine, spacing, 0.0005)
            .map_err(|_| format!("cannot sample line {}", motion.line))?;
        for p in &points {
            if (p.pose.axis[2] - 1.).abs() > 1e-9 {
                return Err("reference requires a vertical ball tool".into());
            }
        }
        for pair in points.windows(2) {
            let (a, b) = (pair[0].pose.tip, pair[1].pose.tip);
            if a[2].min(b[2]) <= top {
                segments.push((a, b));
            }
        }
    }
    if segments.is_empty() {
        return Err("no decoded motion reaches the blank".into());
    }
    let relief = trial.target.map(|h| {
        super::relief::measure(
            &segments,
            r,
            trial.pitch,
            h,
            |x, y| trial.coupon.design(x, y),
            spacing / 50.,
        )
    });
    Ok(
        json!({"relief":relief,"spacing_mm":spacing,"grid_mm":CELL,"grids":[sample(&segments,r,0.5,trial.coupon,top),sample(&segments,r,0.25,trial.coupon,top)]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ball_envelope_has_caps_interior_and_vertical_limit() {
        let a = [0., 0., 0.];
        let b = [4., 0., 3.];
        assert!((height([2., 0.], a, b, 1.) - 1.25).abs() < 1e-12);
        assert_eq!(height([0., 0.], a, b, 1.), 0.);
        assert_eq!(height([0., 0.], a, [0., 0., -1.], 1.), -1.);
        assert!(height([5.1, 0.], a, b, 1.).is_infinite());
    }
}

#[cfg(test)]
#[test]
fn narrow_gouge_is_detected_even_after_shifting_the_grid() {
    // A 0.1 mm spherical probe intrudes 0.04 mm below the seam at the origin.
    let p = [0., 0., -0.04];
    for offset in [0.25, 0.5] {
        let grid = sample(&[(p, p)], 0.1, offset, super::Coupon::Saddle, 1.);
        assert!(grid["max_gouge_mm"].as_f64().unwrap() > 0.);
    }
}
