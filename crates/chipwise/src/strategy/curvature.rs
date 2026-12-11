//! Curvature-adaptive row placement for a ball tool over a smooth patch.
//! A host supplies aligned rows of surface samples in increasing cross-feed
//! order. The result is a set of fractional row indices to resample on the
//! original surface. Keep sharp edges and disconnected trims in separate grids.
//!
//! This is a local second-order estimate. Projection, contact checks, links
//! and measurement of the posted result remain the caller's responsibility.

use crate::freeform::SurfaceSample;
use chipwise_geom::Vec3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpacingError {
    InvalidTarget,
    InvalidGrid,
    /// The sampled ball-center offset folds or degenerates here.
    NonRegularOffset {
        row: usize,
        column: usize,
    },
    RowLimit,
}

/// Exact planar contact pitch for ball radius and cusp height in mm.
pub fn planar_pitch(radius: f64, cusp: f64) -> Result<f64, SpacingError> {
    if !(radius.is_finite() && cusp > 0. && cusp < radius) {
        return Err(SpacingError::InvalidTarget);
    }
    let pitch = 2. * (cusp * (2. * radius - cusp)).sqrt();
    if !pitch.is_finite() || pitch <= 0. {
        return Err(SpacingError::InvalidTarget);
    }
    Ok(pitch)
}

// Secants of contact P and ball center C=P+Rn, in mm.
fn delta(a: &SurfaceSample, b: &SurfaceSample, r: f64) -> Result<(Vec3, Vec3), SpacingError> {
    let p = Vec3::from_array(b.point) - Vec3::from_array(a.point);
    let [na, nb] = [a, b].map(|s| Vec3::from_array(s.normal));
    if !p.is_finite() || !na.is_normalized() || !nb.is_normalized() || na.dot(nb) <= 0. {
        return Err(SpacingError::InvalidGrid);
    }
    Ok((p, p + r * (nb - na)))
}

/// Choose the strictest sampled spacing along each strip, then equalize
/// accumulated spacing demand across the patch. Each output row spans the
/// entire feed direction. Both boundary rows are always included.
///
/// Each grid row follows feed (never reverse alternate rows here). Columns
/// correspond across neighboring rows. Interpolate the cross-feed parameter
/// between samples and evaluate new contact points there. Use a grid dense
/// enough to resolve the variation of the normals between passes.
pub fn ball_rows(
    grid: &[Vec<SurfaceSample>],
    radius: f64,
    cusp: f64,
    max_rows: usize,
) -> Result<Vec<f64>, SpacingError> {
    let pitch = planar_pitch(radius, cusp)?;
    let cols = grid.first().map_or(0, Vec::len);
    if grid.len() < 2 || cols < 2 || grid.iter().any(|r| r.len() != cols) {
        return Err(SpacingError::InvalidGrid);
    }
    let mut cumulative = vec![0.];
    let mut total = 0.;
    for (i, pair) in grid.windows(2).enumerate() {
        let mut demand = 0.0_f64;
        for j in 0..cols {
            let (p, c) = delta(&pair[0][j], &pair[1][j], radius)?;
            let mut strictest = 0.0_f64;
            for row in pair {
                let (f, g) = delta(
                    &row[j.saturating_sub(1)],
                    &row[(j + 1).min(cols - 1)],
                    radius,
                )?;
                // Contact-normal height to second order is dP·dC/(2R).
                // Minimize along feed to account for the swept ball, rather
                // than treating a path as a collection of isolated poses.
                let along = f.dot(g);
                let mixed = 0.5 * (p.dot(g) + f.dot(c));
                let transverse = p.dot(c) - mixed * mixed / along;
                if !(along.is_finite() && along > 0. && transverse > 0. && transverse.is_finite()) {
                    return Err(SpacingError::NonRegularOffset { row: i, column: j });
                }
                strictest = strictest.max(transverse.sqrt());
            }
            demand = demand.max(strictest / pitch);
        }
        total += demand;
        if !total.is_finite() || total.ceil() >= max_rows as f64 {
            return Err(SpacingError::RowLimit);
        }
        cumulative.push(total);
    }
    let intervals = total.ceil() as usize;
    let mut positions = Vec::new();
    positions
        .try_reserve_exact(intervals + 1)
        .map_err(|_| SpacingError::RowLimit)?;
    positions.push(0.);
    let mut i = 0;
    for k in 1..intervals {
        let at = total * (k as f64 / intervals as f64);
        while cumulative[i + 1] < at {
            i += 1;
        }
        positions.push(i as f64 + (at - cumulative[i]) / (cumulative[i + 1] - cumulative[i]));
    }
    positions.push((grid.len() - 1) as f64);
    Ok(positions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::freeform::Trim;
    fn grid(k: f64) -> Vec<Vec<SurfaceSample>> {
        (0..=40)
            .map(|i| {
                let y = (f64::from(i) - 20.) / 10.;
                [0., 1.]
                    .map(|x| SurfaceSample {
                        point: [x, y, 0.5 * k * y * y],
                        normal: Vec3::new(0., -k * y, 1.).normalize().to_array(),
                        du: [1., 0., 0.],
                        dv: [0., 1., k * y],
                        uv: [x, y],
                        trim: Trim::Interior,
                    })
                    .to_vec()
            })
            .collect()
    }
    #[test]
    fn curvature_pitch_matches_flat_sagitta_and_varies_with_sign() {
        let pitch = planar_pitch(3., 0.005).unwrap();
        assert!((3. - (9. - pitch * pitch / 4.).sqrt() - 0.005).abs() < 1e-12);
        let rows = |k| ball_rows(&grid(k), 3., 0.005, 100).unwrap();
        let flat = rows(0.);
        assert_eq!(flat.len(), (4. / pitch).ceil() as usize + 1);
        assert!(rows(-0.15).len() > flat.len() && flat.len() > rows(0.15).len());
        assert_eq!([flat[0], *flat.last().unwrap()], [0., 40.]);
        assert!(flat.windows(2).all(|w| w[0] < w[1]));
    }
    #[test]
    fn fractional_demand_counts_both_endpoints_toward_the_limit() {
        // 3.5 pitches require four intervals and five rows.
        let h = 3. - (9.0_f64 - (2.0_f64 / 3.5).powi(2)).sqrt();
        assert_eq!(ball_rows(&grid(0.), 3., h, 4), Err(SpacingError::RowLimit));
        assert_eq!(ball_rows(&grid(0.), 3., h, 5).unwrap().len(), 5);
    }
    #[test]
    fn curvature_rejects_folded_offsets_and_unbounded_work() {
        assert!(matches!(
            ball_rows(&grid(0.5), 3., 0.005, 100),
            Err(SpacingError::NonRegularOffset { .. })
        ));
        assert_eq!(
            ball_rows(&grid(0.), 3., 0.005, 4),
            Err(SpacingError::RowLimit)
        );
        assert_eq!(planar_pitch(3., f64::NAN), Err(SpacingError::InvalidTarget));
        assert_eq!(ball_rows(&[], 3., 0.005, 4), Err(SpacingError::InvalidGrid));
    }
}
