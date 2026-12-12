//! How long the ways between two pieces take, for choosing among them.
//!
//! The estimates order the candidates; the checks still decide which of
//! them are clear. Use the same controller timing as within a piece,
//! including the mode at corners and stops at rapid transitions.

use chipwise_contact::ToolPose;
use chipwise_geom::Vec3;
use chipwise_kinematics::lower::timing::Rates;
use chipwise_kinematics::{MachineModel, Setup};
use chipwise_toolpath::{Clearance, MoveKind};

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
    machine: Option<Arc<(MachineModel, Setup)>>,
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
            machine: None,
        })))
    }

    // A log belongs to one operation on one machine and setup. Share
    // that model between all of its asynchronous comparison records.
    pub(super) fn machine(&self, machine: MachineAdmissible<'_>) -> Arc<(MachineModel, Setup)> {
        self.0
            .lock()
            .expect("timing log")
            .machine
            .get_or_insert_with(|| Arc::new((machine.model.clone(), machine.setup.clone())))
            .clone()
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

/// Seconds for a straight run of `delta` at `feed` mm/min.
pub(super) fn seconds(machine: Option<MachineAdmissible<'_>>, delta: Vec3, feed: f64) -> f64 {
    let length = delta.length();
    if length == 0.0 {
        return 0.0;
    }
    let requested = feed / (60.0 * length);
    let Some(machine) = machine else {
        return requested.recip();
    };
    let [xx, xy, xz, _, yx, yy, yz, _, zx, zy, zz, _, ..] = machine.setup.work_from_part;
    let work = Vec3::new(
        delta.dot(Vec3::new(xx, xy, xz)),
        delta.dot(Vec3::new(yx, yy, yz)),
        delta.dot(Vec3::new(zx, zy, zz)),
    );
    let mut rates = Rates::default();
    for &joint in machine.model.linear() {
        rates.constrain(joint, work[joint.name.index()].abs(), 0.0);
    }
    rates.profile(requested).duration()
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
        if checks.options.transfers.between == Between::StayLow {
            // Its order and before() ignore the times entirely.
            return Self {
                stay_down: 0.0,
                minimum_lift: 0.0,
                retract: 0.0,
            };
        }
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
        let exact = checks.options.transfers.exact_link_corners;
        let axis = from.axis.get();
        let delta = to.tip - from.tip;
        let rise = delta.dot(axis);
        let across = delta - axis * rise;
        // Stock above each end, and the drop onto `to` fed from just above it.
        let above_from = checks.stock_top(from).max(0.0);
        let above_to = checks.stock_top(to).max(0.0);
        let safe = checks.options.clearance.safe_distance.max(0.0);
        let lift = (rise.max(0.0) + above_to).max(above_from)
            + checks.travel_margin(checks.options.stock.margin)
            + checks.options.transfers.min_lift_stock_gap;
        let lift = lift.max(checks.options.transfers.min_lift_height);
        let rapid_air = checks.options.transfers.rapid_air_links;
        let via = raise(surface, checks.options.clearance.retract_distance);
        let height = |pose: ToolPose| {
            exit(via, pose).map_or(f64::INFINITY, |top| (top.tip - pose.tip).dot(axis))
        };
        let (up, down) = (height(from), height(to));
        let evaluate = move |machine: Option<MachineAdmissible<'_>>, feeds: MoveFeeds| {
            use MoveKind::{Link, Plunge, Rapid, Retract};
            let rapid = feeds.rapid.or(rapid).unwrap_or(feeds.link);
            let shift = if rapid_air { Rapid } else { Link };
            let leg = |a: Vec3, b: Vec3, kind| (a.to_array(), b.to_array(), feeds.for_kind(kind));
            let time = |legs: &[_]| super::in_piece::polyline_seconds(machine, exact, legs, rapid);
            let origin = Vec3::ZERO;
            let land = |height: f64| delta + axis * (above_to + safe).min(height);
            let a = axis * lift;
            let b = a + across;
            let c = land(lift - rise);
            let retract = if up.is_finite() && down.is_finite() {
                let fed = axis * above_from.min(up);
                let a = axis * up;
                let b = a + across;
                let c = land(down);
                time(&[
                    leg(origin, fed, Retract),
                    leg(fed, a, Rapid),
                    leg(a, b, Rapid),
                    leg(b, c, Rapid),
                    leg(c, delta, Plunge),
                ])
            } else {
                f64::INFINITY
            };
            Self {
                stay_down: time(&[leg(origin, delta, Link)]),
                minimum_lift: time(&[
                    leg(origin, a, Retract),
                    leg(a, b, shift),
                    leg(b, c, Rapid),
                    leg(c, delta, Plunge),
                ]),
                retract,
            }
        };
        let result = evaluate(machine, feeds);
        if let Some(log) = &checks.options.runtime.timing_log
            && checks.options.transfers.between == Between::Quickest
        {
            let order = result.order(Between::Quickest);
            let owned = machine.map(|m| log.machine(m));
            log.keep(move |now| {
                let machine = owned
                    .as_deref()
                    .map(|(model, setup)| MachineAdmissible { model, setup });
                evaluate(machine, now).order(Between::Quickest) == order
            });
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
