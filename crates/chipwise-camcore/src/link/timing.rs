//! How long the ways between two pieces take, for choosing among them.
//!
//! The estimates order the candidates; the checks still decide which of
//! them are clear. They count each straight run from rest to rest at its
//! feed, bounded by the machine's axes where the machine is known.

use chipwise_contact::ToolPose;
use chipwise_geom::Vec3;
use chipwise_kinematics::lower::timing::Rates;
use chipwise_toolpath::Clearance;

use crate::axis::MachineAdmissible;

use super::{
    Between,
    check::Checks,
    clearance::{exit, raise},
};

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
        let machine = checks
            .env
            .admissible
            .machine()
            .filter(|machine| machine.model.rotaries().is_empty());
        let feeds = checks.job.feeds;
        let rapid = rapid_rate(checks);
        let run = |delta: Vec3, feed: f64| seconds(machine, delta, feed);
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
            run(axis * (height - fed), rapid) + run(axis * fed, feeds.plunge)
        };

        let stay_down = run(delta, feeds.link);

        let lift = (rise.max(0.0) + above_to).max(above_from)
            + checks.travel_margin(checks.options.stock_margin)
            + checks.options.min_lift_stock_gap;
        let lift = lift.max(checks.options.min_lift_height);
        let shift = if checks.options.rapid_air_links {
            rapid
        } else {
            feeds.link
        };
        let minimum_lift = run(axis * lift, feeds.retract) + run(across, shift) + land(lift - rise);

        let via = raise(surface, checks.options.retract_distance);
        let height = |pose: ToolPose| {
            exit(via, pose).map_or(f64::INFINITY, |top| (top.tip - pose.tip).dot(axis))
        };
        let (up, down) = (height(from), height(to));
        let retract = if up.is_finite() && down.is_finite() {
            let fed = above_from.min(up);
            run(axis * fed, feeds.retract)
                + run(axis * (up - fed), rapid)
                + run(across, rapid)
                + land(down)
        } else {
            f64::INFINITY
        };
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
        Self {
            stay_down,
            minimum_lift,
            retract,
        }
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
