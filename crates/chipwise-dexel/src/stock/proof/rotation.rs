//! Whole-interval support of an assembly following a shortest-arc turn.
//! This fast rejection precedes local stock and angular subdivision.
use super::*;
use chipwise_geom::array::{add, normalize};

impl Profile {
    /// Bound a uniform shortest-arc turn of an unmodified profile at
    /// matching tip parameters. Use the same bounds for checking the
    /// assembly and for committing the material that it removed.
    pub fn with_turn(self, from: Point, to: Point) -> Result<Self, Stop> {
        if self.angle != 0. {
            return Err(Stop::Invalid);
        }
        let angle = super::super::seed::interval::axis_angle(from, to).ok_or(Stop::Invalid)?;
        let mut profile = self.with_angle(angle)?;
        if angle > 0.
            && let Some((z, _)) = profile.ball()
        {
            // The second derivative of the axis offset has norm at most
            // |z| θ². Linear interpolation on [0,1] thus incurs at most
            // one eighth that error at matching motion fractions.
            let bend = ((angle * angle).next_up() * z.abs()).next_up();
            profile = profile.with_ball_chord(to, (bend / 8.).next_up())?;
        }
        Ok(profile)
    }
}

impl Prefix {
    /// Clear the entire moving assembly against the original enclosure
    /// when possible. The tip follows the supplied chord, and the axis
    /// takes a shortest arc from the starting axis to `end_axis`. The
    /// supplied profile must be unturned. Include any displacement beyond
    /// this nominal turn in the stroke and profile errors. A miss requires
    /// another proof. No cuts or returns are inferred.
    pub fn exterior_turn(
        &self,
        stroke: &Stroke,
        end_axis: Point,
        policy: Policy,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        self.ready(budget)?;
        budget.charge(1 + stroke.profile.bands.len())?;
        let pad = stroke.chord()?.pad;
        if stroke.profile.angle != 0.
            || !(0.0..=1e-10).contains(&(norm(end_axis) - 1.).abs())
            || ![policy.cutter_gap, policy.body_gap]
                .into_iter()
                .all(|g| (0.0..=1e12).contains(&g))
        {
            return Err(Stop::Invalid);
        }
        let a = normalize(stroke.from.axis).ok_or(Stop::Invalid)?;
        let b = normalize(end_axis).ok_or(Stop::Invalid)?;
        // Non-antipodal minor-arc directions are normalized convex
        // combinations. The minimum unnormalized length occurs halfway.
        // Normalizing a near-unit vector (three products, two sums, sqrt
        // and division), then taking this norm, costs <64 eps absolute.
        let slack = 64. * f64::EPSILON;
        let low = 0.5 * norm(add(a, b)) - slack;
        if low <= 0. {
            return Ok(false);
        }
        let range: [(f64, f64, f64); 3] = std::array::from_fn(|k| {
            let min = a[k].min(b[k]) - slack;
            let max = a[k].max(b[k]) + slack;
            let min = if min < 0. {
                (min / low).next_down().max(-1.)
            } else {
                min
            };
            let max = if max > 0. {
                (max / low).next_up().min(1.)
            } else {
                max
            };
            let nearest = min.max(-max).max(0.);
            // A disk perpendicular to u has support r*sqrt(1-u[k]^2).
            let radial = (1. - (nearest * nearest).next_down())
                .next_up()
                .sqrt()
                .next_up();
            (min, max, radial)
        });
        let stock = self.bounds();
        Ok(stroke.profile.bands.iter().all(|band| {
            let gap = if band.component == Component::Cutter {
                if stroke.cutting {
                    return true;
                }
                policy.cutter_gap
            } else {
                policy.body_gap
            };
            (0..3).any(|k| {
                let (u, v, radial) = range[k];
                let heights = [u * band.low, v * band.low, u * band.high, v * band.high];
                let radius = ((radial * band.radius).next_up() + (pad + gap).next_up()).next_up();
                let min = heights
                    .into_iter()
                    .fold(f64::INFINITY, f64::min)
                    .next_down();
                let max = heights
                    .into_iter()
                    .fold(f64::NEG_INFINITY, f64::max)
                    .next_up();
                let x = stroke.from.tip[k];
                let y = stroke.end[k];
                ((x.min(y) + min).next_down() - radius).next_down() > stock.max[k]
                    || ((x.max(y) + max).next_up() + radius).next_up() < stock.min[k]
            })
        }))
    }
}
