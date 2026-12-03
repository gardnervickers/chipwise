//! Circular channel advances on the swept racetrack centreline.

use crate::section::{ExceptionKind, PassFamily, Point};

use crate::plan::{
    Block, Notice, Planner, Shape, Stage, Trial,
    geometry::{add, left, scale},
};

const WALL_ALLOWANCE: f64 = 0.012;
const MAX_ARCS_PER_END: usize = 4;
const SPACING_BISECTIONS: usize = 8;

enum ArcTrial {
    Empty,
    Blocked(Block),
    Cut(Trial),
}

impl Planner<'_> {
    /// The source raceway already slots the centre. Only the working nose of
    /// each machining circle can fit a channel narrower than its diameter.
    pub(super) fn try_channel_end(
        &mut self,
        end: Point,
        outward: Point,
        extension: f64,
        width: f64,
    ) {
        let reach = extension - WALL_ALLOWANCE;
        let half_width = 0.5 * width - WALL_ALLOWANCE;
        if reach <= self.material.pitch || half_width <= 0.0 {
            return;
        }
        let profile = self.profile.clone();
        let _timer = profile.measure(Stage::EngagementControl);
        // Size the orbit by the same transverse clearance scale used by the
        // ordinary open-cut radius limit in an enclosed corridor.
        let corridor_radius = (0.5 * width + self.field.pitch).max(1.4 * self.spacing);
        let orbit = 1.01 * self.minimum_radius(end).min(corridor_radius);
        // Bottleneck width in material coordinates includes the cutter.
        // The unrestricted reference is one tool diameter plus one stepover.
        let diameter = 2.0 * self.radius;
        let aim = self.aim * ((diameter + width) / (diameter + self.step)).min(1.0);
        let angle = (half_width / orbit).clamp(0.0, 0.95).asin();
        let chord_angle = (1.0 - 0.02 / orbit).clamp(-1.0, 1.0).acos() * 2.0;
        let samples = (2.0 * angle / chord_angle).ceil().max(8.0) as usize;
        // The rails may have stopped short before reaching the source
        // endpoint. Start the spacing bracket within the swept raceway.
        let mut advance = -orbit;
        let mut failure = Block {
            at: end,
            reason: "no loaded channel arc past the swept raceway",
        };
        for _ in 0..MAX_ARCS_PER_END {
            if reach - advance <= WALL_ALLOWANCE {
                return;
            }
            let mut best = None;
            let (mut low, mut high) = (advance, reach);
            for i in 0..=SPACING_BISECTIONS {
                if high - low <= WALL_ALLOWANCE && i != 0 {
                    break;
                }
                let station = if i == 0 { high } else { 0.5 * (low + high) };
                let centre = add(end, scale(outward, station - orbit));
                let points = channel_arc(centre, outward, orbit, angle, samples);
                match self.try_channel_arc(points, aim) {
                    ArcTrial::Empty => low = station,
                    ArcTrial::Blocked(block) => {
                        high = station;
                        failure = block;
                    }
                    ArcTrial::Cut(trial) => {
                        low = station;
                        best = Some((station, trial));
                    }
                }
            }
            let Some((station, mut trial)) = best else {
                break;
            };
            trial.front = true;
            let first = self.path.len();
            self.fallbacks.push(Notice {
                kind: "channel_trochoid",
                location: trial.chain[0],
                reason: "centreline arc spaced by local engagement against the remaining stock",
            });
            self.commit_as(trial, PassFamily::Trochoid);
            self.record_pocket_exception(
                first,
                &[
                    ExceptionKind::Family,
                    ExceptionKind::ShortFamilyPass,
                    ExceptionKind::TinyMove,
                ],
                "The channel end admits only the working portion of a machining circle on its centreline.",
            );
            advance = station;
        }
        self.fallbacks.push(Notice {
            kind: "channel_trochoid_fallback",
            location: failure.at,
            reason: failure.reason,
        });
    }

    fn try_channel_arc(&self, points: Vec<Point>, aim: f64) -> ArcTrial {
        let loaded = |pair: &[Point]| !self.material.clear_capsule(pair[0], pair[1], self.radius);
        let Some(first) = points.windows(2).position(loaded) else {
            return ArcTrial::Empty;
        };
        let last = points.windows(2).rposition(loaded).unwrap();
        // Leave one clear chord for the tangent join. Omit the unused part
        // of the circle on the other side of the terminal stock.
        let path = &points[first.saturating_sub(1)..=last + 1];
        match self.approach(path, false, Shape::Front) {
            Err(block) => ArcTrial::Blocked(block),
            Ok(trial) if trial.blocked.is_some() => ArcTrial::Blocked(trial.blocked.unwrap()),
            Ok(trial) if trial.peak > aim => {
                self.profile
                    .guard("channel_engagement_deg", path[0], trial.peak, aim);
                ArcTrial::Blocked(Block {
                    at: path[0],
                    reason: "channel arc exceeds the width-reduced engagement aim",
                })
            }
            Ok(trial) => ArcTrial::Cut(trial),
        }
    }
}

fn channel_arc(
    centre: Point,
    outward: Point,
    radius: f64,
    angle: f64,
    samples: usize,
) -> Vec<Point> {
    let across = left(outward);
    (0..=samples)
        .map(|i| {
            let phi = angle * (2.0 * i as f64 / samples as f64 - 1.0);
            let (sine, cosine) = phi.sin_cos();
            add(
                centre,
                add(
                    scale(outward, cosine * radius),
                    scale(across, sine * radius),
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_arc_keeps_the_machining_circle_on_the_ridge() {
        let points = channel_arc([3.0, 4.0], [1.0, 0.0], 3.0, (0.6_f64 / 3.0).asin(), 8);
        assert_eq!(points[4], [6.0, 4.0]);
        assert_eq!(points[0][1], 3.4);
        assert_eq!(points[8][1], 4.6);
        assert!(points.windows(2).all(|w| w[0][1] < w[1][1]));
    }
}
