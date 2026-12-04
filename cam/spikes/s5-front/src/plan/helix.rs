//! Expand pocket entries against the stock left by the preceding motion.

use chipwise_ops_prismatic::adaptive::DEFAULT_RAMP_ANGLE;

use crate::{
    certification::TravelDomain,
    clearance::ClearedColumns,
    section::{Level, MoveKind, Path, PathPoint, Point},
    tolerance::POSTED_TOLERANCE_MM,
};

use super::{
    LINK_MARGIN,
    geometry::distance,
    link::{at, lifted_path},
};

pub(crate) struct HelixEntry {
    pub(crate) before_pass: usize,
    /// One counterclockwise turn, closed by repeating the first point.
    pub(crate) orbit: Vec<Point>,
}

impl HelixEntry {
    pub(crate) fn anchor(
        &self,
        level: &Level,
        stock: &ClearedColumns,
    ) -> Result<PathPoint, String> {
        let descent = self.descent(level, stock)?;
        Ok(at(
            descent[0].xy(),
            stock.model.blank_max[2] + LINK_MARGIN,
            MoveKind::Rapid,
        ))
    }

    pub(super) fn append(
        &self,
        path: &mut Path,
        level: &Level,
        stock: &mut ClearedColumns,
        domain: &TravelDomain,
        rapid_floor: f64,
    ) -> Result<(), String> {
        if !self
            .orbit
            .windows(2)
            .all(|edge| domain.legal(edge[0], edge[1]))
        {
            return Err(format!(
                "Level {} helix leaves the cutter-centre domain",
                level.level
            ));
        }
        let descent = self.descent(level, stock)?;
        let start = descent[0];
        let from = *path.last().ok_or("Level helix has no arrival anchor")?;
        if from.xy() != start.xy() {
            if !stock.clear_posted_axial(from.xy(), from.z_chart_depth) {
                return Err(format!(
                    "Level {} helix transfer has no clear departure",
                    level.level
                ));
            }
            let transit = rapid_floor
                .max(stock.model.blank_max[2] + LINK_MARGIN)
                .max(from.z_chart_depth);
            let target = at(start.xy(), transit, MoveKind::Rapid);
            path.extend(lifted_path(
                from,
                target,
                stock,
                transit,
                rapid_floor,
                [start.xy()],
            ));
        }

        let current = *path.last().unwrap();
        if current.z_chart_depth != start.z_chart_depth {
            let kind = if current.z_chart_depth < start.z_chart_depth {
                if !stock.clear_posted_axial(start.xy(), current.z_chart_depth) {
                    return Err(format!(
                        "Level {} helix has no clear departure",
                        level.level
                    ));
                }
                MoveKind::Retract
            } else {
                MoveKind::Rapid
            };
            path.push(PathPoint { kind, ..start });
        }
        for pair in descent.windows(2) {
            stock.stamp(pair[0], pair[1]);
            path.push(pair[1]);
        }

        // The floor lap is a linear sweep with no native curve uncertainty.
        // Keep Ramp on the motion so it uses the programmed entry feed.
        for &point in &self.orbit[1..] {
            let swept = at(point, level.depth, MoveKind::Cut);
            stock.stamp(*path.last().unwrap(), swept);
            path.push(PathPoint {
                kind: MoveKind::Ramp,
                ..swept
            });
        }
        Ok(())
    }

    fn descent(&self, level: &Level, stock: &ClearedColumns) -> Result<Path, String> {
        let orbit = &self.orbit;
        if orbit.len() < 4
            || orbit.first() != orbit.last()
            || orbit.iter().flatten().any(|x| !x.is_finite())
            || orbit.windows(2).any(|edge| edge[0] == edge[1])
        {
            return Err("Invalid pocket helix orbit".into());
        }
        let top = orbit
            .windows(2)
            .map(|edge| stock.clear_height(edge[0], edge[1], LINK_MARGIN))
            .fold(level.top, f64::max)
            .min(stock.model.blank_max[2])
            + POSTED_TOLERANCE_MM;
        let run = (top - level.depth) / DEFAULT_RAMP_ANGLE.tan();
        let circumference: f64 = orbit
            .windows(2)
            .map(|edge| distance(edge[0], edge[1]))
            .sum();
        let segments = orbit.len() - 1;
        let budget = segments.saturating_mul(1_000).min(200_000);
        if !(run.is_finite() && run > 0.0 && circumference.is_finite() && circumference > 0.0)
            || run > circumference * (budget / segments) as f64
        {
            return Err("Pocket helix exceeds the entry motion budget".into());
        }
        // Work backwards from the fixed landing phase, taking whole chords
        // until the complete depth change fits within the ramp angle.
        let mut reverse = vec![(orbit[0], 0.0)];
        let mut length = 0.0;
        for edge in orbit.windows(2).rev().cycle().take(budget) {
            length += distance(edge[0], edge[1]);
            reverse.push((edge[0], length));
            if length >= run {
                break;
            }
        }
        if length < run {
            return Err("Pocket helix exceeds the entry motion budget".into());
        }
        Ok(reverse
            .into_iter()
            .rev()
            .map(|(point, remaining)| {
                at(
                    point,
                    level.depth + (top - level.depth) * remaining / length,
                    MoveKind::Ramp,
                )
            })
            .collect())
    }
}
