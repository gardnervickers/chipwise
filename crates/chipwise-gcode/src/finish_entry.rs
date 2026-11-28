//! Entry geometry and feed-time checks with planner-supplied operation roles.
use crate::contract::{Finding, Plane, Segment, Severity, Xyz};

const MAX_RAMP_STROKES: usize = 24;
const MAX_RAMP_ANGLE_DEG: f64 = 3.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FeedRole {
    Cutting,
    Plunge,
    Ramp,
}

pub struct FinishFeed {
    pub line: usize,
    pub endpoint: Xyz,
    pub xy_mm: f64,
    pub z_mm: f64,
    pub minutes: f64,
    pub role: FeedRole,
}

impl FinishFeed {
    /// A controller can lower one planned ramp stroke into several blocks.
    /// Keep the whole stroke for the minimum-distance and reversal checks.
    pub fn readback<'a>(
        segments: impl IntoIterator<Item = &'a Segment>,
        role: FeedRole,
    ) -> Option<Self> {
        let mut segments = segments.into_iter().filter(|segment| segment.is_feed());
        let first = segments.next()?;
        let mut feed = Self {
            line: first.line,
            endpoint: first.end_machine,
            xy_mm: 0.,
            z_mm: 0.,
            minutes: 0.,
            role,
        };
        for segment in std::iter::once(first).chain(segments) {
            let start = segment.start_machine;
            let end = segment.end_machine;
            let dz = (end[2] - start[2]).abs();
            let xy = segment
                .arc
                .as_ref()
                .filter(|arc| arc.plane == Plane::Xy)
                .map_or_else(
                    || (end[0] - start[0]).hypot(end[1] - start[1]),
                    |arc| {
                        (start[0] - arc.center_machine[0]).hypot(start[1] - arc.center_machine[1])
                            * arc.sweep_radians.abs()
                    },
                );
            feed.endpoint = end;
            feed.xy_mm += xy;
            feed.z_mm += dz;
            if let Some(rate) = segment.feed_mm_min.filter(|rate| *rate > 0.) {
                feed.minutes += xy.hypot(dz) / rate;
            }
        }
        Some(feed)
    }
}

pub fn check(
    feeds: impl IntoIterator<Item = FinishFeed>,
    diameter_mm: f64,
    position_tolerance_mm: f64,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut strokes = 0;
    let mut total_minutes = 0.;
    let mut entry_minutes = 0.;
    let mut first_entry = None;
    let maximum_gradient = MAX_RAMP_ANGLE_DEG.to_radians().tan();
    for feed in feeds {
        total_minutes += feed.minutes;
        if feed.role != FeedRole::Cutting {
            first_entry.get_or_insert((feed.line, feed.endpoint));
            entry_minutes += feed.minutes;
        }
        if feed.role != FeedRole::Ramp {
            strokes = 0;
            continue;
        }
        strokes += 1;
        let mut report = |code: &str, message: String| {
            if findings.iter().any(|issue: &Finding| issue.code == code) {
                return;
            }
            findings.push(Finding {
                severity: Severity::Error,
                code: code.into(),
                line: Some(feed.line),
                xyz: Some(feed.endpoint),
                message,
            });
        };
        if feed.xy_mm + position_tolerance_mm < diameter_mm {
            report(
                "finish_ramp_too_short",
                format!(
                    "Finish entry ramp travels {:.3} mm in XY, below the {:.3} mm cutter diameter.",
                    feed.xy_mm, diameter_mm
                ),
            );
        }
        if feed.z_mm > feed.xy_mm * maximum_gradient + position_tolerance_mm {
            report(
                "finish_ramp_too_steep",
                format!("Finish entry ramp exceeds {MAX_RAMP_ANGLE_DEG:.0} degrees."),
            );
        }
        if strokes > MAX_RAMP_STROKES {
            report(
                "finish_ramp_excessive_strokes",
                format!("Finish entry exceeds {MAX_RAMP_STROKES} consecutive ramp strokes."),
            );
        }
    }
    if let Some((line, xyz)) = first_entry
        && total_minutes > 0.
        && entry_minutes / total_minutes > 0.5
    {
        findings.push(Finding {
            severity: Severity::Warning,
            code: "finish_entry_dominates_time".into(),
            line: Some(line),
            xyz: Some(xyz),
            message: format!(
                "Plunge and ramp moves account for {:.0}% of this finish operation's feed time. Clear an entry area first or adjust its machining boundary.",
                100. * entry_minutes / total_minutes
            ),
        });
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_degenerate_entries_and_feed_time() {
        let feeds = (1..=28).map(|line| FinishFeed {
            line,
            endpoint: [0.; 3],
            xy_mm: 0.045,
            z_mm: 0.17,
            minutes: 0.001,
            role: FeedRole::Ramp,
        });
        let issues = check(feeds, 3., 0.001);
        assert_eq!(
            issues
                .iter()
                .map(|issue| issue.code.as_str())
                .collect::<Vec<_>>(),
            [
                "finish_ramp_too_short",
                "finish_ramp_too_steep",
                "finish_ramp_excessive_strokes",
                "finish_entry_dominates_time",
            ]
        );
        assert_eq!(issues[2].line, Some(25));
    }
}
