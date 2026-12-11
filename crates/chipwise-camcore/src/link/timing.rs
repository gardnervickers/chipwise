//! How long the ways between two pieces take, for choosing among them.
//!
//! The estimates order the candidates; the checks still decide which of
//! them are clear. They count each straight run from rest to rest at its
//! feed, bounded by the machine's axes where the machine is known.

use chipwise_contact::ToolPose;
use chipwise_geom::Vec3;
use chipwise_kinematics::lower::timing::Rates;
use chipwise_toolpath::Clearance;

use crate::{axis::MachineAdmissible, pipeline::MoveFeeds};
use std::sync::{Arc, Mutex};

use super::{
    Between,
    check::Checks,
    clearance::{exit, raise},
};

type Decision = Box<dyn Fn(MoveFeeds) -> bool + Send + Sync>;

/// Comparisons that could change the linked path on a feed edit. This is
/// local to a single operation, including all its retries. A retry that
/// would no longer be chosen also invalidates the path.
#[derive(Clone)]
pub struct TimingLog(Arc<Mutex<Log>>);

struct Log {
    original: MoveFeeds,
    // Bound the auxiliary data retained by one path. On overflow we
    // require the original feeds, just as for a non-replayable choice.
    remaining: usize,
    decisions: Vec<Decision>,
}

impl std::fmt::Debug for TimingLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TimingLog")
    }
}

impl PartialEq for TimingLog {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl TimingLog {
    /// Record comparisons made at the operation's resolved rates.
    pub fn new(original: MoveFeeds) -> Self {
        Self(Arc::new(Mutex::new(Log {
            original,
            remaining: 256 * 1024,
            decisions: Vec::new(),
        })))
    }

    /// True when every comparison has the same answer with these rates.
    pub fn holds(&self, feeds: MoveFeeds) -> bool {
        let log = self.0.lock().expect("timing log");
        log.original == feeds
            || (log.remaining != 0 && log.decisions.iter().all(|same| same(feeds)))
    }

    pub(super) fn keep(&self, same: impl Fn(MoveFeeds) -> bool + Send + Sync + 'static) {
        self.record(0, same);
    }

    pub(super) fn record(
        &self,
        extra: usize,
        same: impl Fn(MoveFeeds) -> bool + Send + Sync + 'static,
    ) {
        let mut log = self.0.lock().expect("timing log");
        log.remaining = log
            .remaining
            .saturating_sub(extra + size_of_val(&same) + size_of::<Decision>());
        if log.remaining == 0 {
            log.decisions.clear();
        } else {
            log.decisions.push(Box::new(same));
        }
    }

    /// A feed-dependent decision without an independently replayable test.
    pub(super) fn fixed(&self) {
        let mut log = self.0.lock().expect("timing log");
        log.remaining = 0;
        log.decisions.clear();
    }
}

struct Run {
    length: f64,
    rates: Rates,
}

impl Run {
    fn new(machine: Option<MachineAdmissible<'_>>, delta: Vec3) -> Self {
        let mut rates = Rates::default();
        if let Some(machine) = machine {
            let [xx, xy, xz, _, yx, yy, yz, _, zx, zy, zz, _, ..] = machine.setup.work_from_part;
            let work = Vec3::new(
                delta.dot(Vec3::new(xx, xy, xz)),
                delta.dot(Vec3::new(yx, yy, yz)),
                delta.dot(Vec3::new(zx, zy, zz)),
            );
            for &joint in machine.model.linear() {
                rates.constrain(joint, work[joint.name.index()].abs(), 0.0);
            }
        }
        Self {
            length: delta.length(),
            rates,
        }
    }

    fn seconds(&self, feed: f64) -> f64 {
        if self.length == 0.0 {
            return 0.0;
        }
        self.rates.profile(feed / (60.0 * self.length)).duration()
    }
}

/// Seconds for a straight run of `delta` at `feed` mm/min.
pub(super) fn seconds(machine: Option<MachineAdmissible<'_>>, delta: Vec3, feed: f64) -> f64 {
    Run::new(machine, delta).seconds(feed)
}

/// The machine's rapid traverse rate, or the link feed where none is known.
pub(super) fn rapid_rate(checks: &Checks<'_, '_, '_>) -> f64 {
    checks
        .job
        .feeds
        .rapid
        .or_else(|| {
            checks
                .env
                .admissible
                .machine()
                .and_then(|machine| machine.model.machine().max_rapid_mm_min)
        })
        .unwrap_or(checks.job.feeds.link)
}

/// The ways from the end of one piece to the start of the next, in the
/// order to try them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    /// At or near the cutting height: a direct chord, a step, or a small lift.
    StayDown,
    /// Up just over the stock between the two, across and down.
    MinimumLift,
    /// Up to the operation's retract surface, across and down.
    Retract,
}

/// Estimated seconds of each way between `from` and `to`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Estimate {
    stay_down: f64,
    minimum_lift: f64,
    retract: f64,
}

impl Estimate {
    pub(super) fn new(
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        from: ToolPose,
        to: ToolPose,
    ) -> Self {
        let machine = checks
            .env
            .admissible
            .machine()
            .filter(|machine| machine.model.rotaries().is_empty());
        let feeds = checks.job.feeds;
        let rapid = checks
            .env
            .admissible
            .machine()
            .and_then(|m| m.model.machine().max_rapid_mm_min);
        let run = |delta| Run::new(machine, delta);
        let axis = from.axis.get();
        let delta = to.tip - from.tip;
        let rise = delta.dot(axis);
        let across = delta - axis * rise;
        // Stock above each end, and the drop onto `to` fed from just above it.
        let above_from = checks.stock_top(from).max(0.0);
        let above_to = checks.stock_top(to).max(0.0);
        let safe = checks.options.safe_distance.max(0.0);
        let land = |height: f64| {
            let fed = (above_to + safe).min(height);
            (run(axis * (height - fed)), run(axis * fed))
        };

        let stay = run(delta);

        let lift = (rise.max(0.0) + above_to).max(above_from)
            + checks.travel_margin(checks.options.stock_margin)
            + checks.options.min_lift_stock_gap;
        let lift = lift.max(checks.options.min_lift_height);
        let rapid_air = checks.options.rapid_air_links;
        let lift_up = run(axis * lift);
        let traverse = run(across);
        let (descent, plunge) = land(lift - rise);

        let via = raise(surface, checks.options.retract_distance);
        let height = |pose: ToolPose| {
            exit(via, pose).map_or(f64::INFINITY, |top| (top.tip - pose.tip).dot(axis))
        };
        let (up, down) = (height(from), height(to));
        let full = (up.is_finite() && down.is_finite()).then(|| {
            let fed = above_from.min(up);
            (run(axis * fed), run(axis * (up - fed)), land(down))
        });
        let evaluate = move |feeds: MoveFeeds| {
            let rapid = feeds.rapid.or(rapid).unwrap_or(feeds.link);
            let shift = if rapid_air { rapid } else { feeds.link };
            Self {
                stay_down: stay.seconds(feeds.link),
                minimum_lift: lift_up.seconds(feeds.retract)
                    + traverse.seconds(shift)
                    + (descent.seconds(rapid) + plunge.seconds(feeds.plunge)),
                retract: full
                    .as_ref()
                    .map_or(f64::INFINITY, |(lower, upper, (down, fed))| {
                        lower.seconds(feeds.retract)
                            + upper.seconds(rapid)
                            + traverse.seconds(rapid)
                            + (down.seconds(rapid) + fed.seconds(feeds.plunge))
                    }),
            }
        };
        let result = evaluate(feeds);
        if let Some(log) = &checks.options.timing_log
            && checks.options.between == Between::Quickest
        {
            let order = result.order(Between::Quickest);
            log.keep(move |now| evaluate(now).order(Between::Quickest) == order);
        }
        let Self {
            stay_down,
            minimum_lift,
            retract,
        } = result;
        let rapid = rapid_rate(checks);
        if std::env::var_os("CHIPWISE_CAM_LINK_DEBUG").is_some() {
            eprintln!(
                "link estimate op={} d={:.1} rise={rise:.2} above_from={above_from:.2} above_to={above_to:.2} lift={lift:.2} up={up:.2} down={down:.2} link={} plunge={} retract_feed={} rapid={rapid} est stay={stay_down:.2} min={minimum_lift:.2} full={retract:.2}",
                checks.job.op.0,
                across.length(),
                feeds.link,
                feeds.plunge,
                feeds.retract
            );
        }
        result
    }

    /// The ways in the order to try them: quickest first, or, staying
    /// low, the lowest first whatever each takes.
    pub(super) fn order(self, between: Between) -> [Way; 3] {
        let mut ways = [
            (Way::StayDown, self.stay_down),
            (Way::MinimumLift, self.minimum_lift),
            (Way::Retract, self.retract),
        ];
        if between == Between::Quickest {
            // Stable: a tie keeps the lower way first.
            ways.sort_by(|a, b| a.1.total_cmp(&b.1));
        }
        ways.map(|(way, _)| way)
    }

    /// Whether `way` comes before `other`.
    pub(super) fn before(self, between: Between, way: Way, other: Way) -> bool {
        let order = self.order(between);
        let rank = |w| order.iter().position(|&o| o == w);
        rank(way) < rank(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timing_log_rejects_changed_answers_and_bounds_what_it_keeps() {
        let feeds = MoveFeeds {
            cut: 2000.0,
            lead: 2000.0,
            plunge: 300.0,
            ramp: 500.0,
            retract: 1500.0,
            link: 2000.0,
            rapid: None,
        };
        let log = TimingLog::new(feeds);
        log.keep(|now| now.link > 1000.0);
        let slower = MoveFeeds {
            link: 1500.0,
            ..feeds
        };
        assert!(log.holds(slower));
        assert!(!log.holds(MoveFeeds {
            link: 500.0,
            ..feeds
        }));
        log.record(1 << 20, |_| true);
        assert!(log.holds(feeds));
        assert!(!log.holds(slower));
    }

    fn estimate(stay_down: f64, minimum_lift: f64, retract: f64) -> Estimate {
        Estimate {
            stay_down,
            minimum_lift,
            retract,
        }
    }

    #[test]
    fn the_quickest_way_goes_first() {
        let slow_floor = estimate(9.0, 4.0, 2.0);
        assert_eq!(
            slow_floor.order(Between::Quickest),
            [Way::Retract, Way::MinimumLift, Way::StayDown]
        );
        assert!(slow_floor.before(Between::Quickest, Way::Retract, Way::StayDown));
    }

    #[test]
    fn staying_low_tries_the_lowest_way_first_whatever_it_takes() {
        let slow_floor = estimate(9.0, 4.0, 2.0);
        assert_eq!(
            slow_floor.order(Between::StayLow),
            [Way::StayDown, Way::MinimumLift, Way::Retract]
        );
    }

    #[test]
    fn a_tie_keeps_the_lower_way_first() {
        let even = estimate(2.0, 2.0, 2.0);
        assert_eq!(
            even.order(Between::Quickest),
            [Way::StayDown, Way::MinimumLift, Way::Retract]
        );
    }
}
