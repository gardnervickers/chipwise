//! How long the ways between two pieces take, for choosing among them.
//!
//! The estimates order the candidates; the checks still decide which of
//! them are clear. Use the same controller timing as within a piece,
//! including the mode at corners and stops at rapid transitions.

use chipwise_contact::ToolPose;
use chipwise_geom::{Unit3, Vec3};
use chipwise_kinematics::lower::timing::Rates;
use chipwise_kinematics::{MachineModel, Setup};
use chipwise_toolpath::{Clearance, Feed, MoveKind};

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

/// A straight run from one part-frame tip to another at a feed.
pub(super) type Leg = ([f64; 3], [f64; 3], Feed);

/// How the machine model times straight tip motion, for ranking ways.
///
/// These are nominal estimates, not the controller's plan, which lowering
/// makes once a way is chosen. Each leg runs at its programmed feed within
/// the profile's feed or rapid ceiling, its path jerk and slowest linear
/// acceleration, and the linear joint velocities. Rotary motion is not
/// timed. A joint limits a leg by its own share of the leg only in a linear
/// joint frame that every rotary state the motion admits agrees on; elsewhere
/// the slowest joint limits every direction. Without a machine the legs run
/// at their feeds.
#[derive(Clone, Copy)]
pub(super) struct Travel<'a> {
    machine: Option<MachineAdmissible<'a>>,
    /// Rows taking a part displacement to linear joint displacements, each
    /// up to its sign.
    joints: Option<[Vec3; 3]>,
}

impl<'a> Travel<'a> {
    /// Motion that may turn the rotaries, as between pieces. Lowering may
    /// change branch or winding even between equal tool axes, so the joint
    /// frame is known only where no rotary turns the part.
    pub(super) fn turning(machine: Option<MachineAdmissible<'a>>) -> Self {
        Self {
            machine,
            joints: machine.and_then(|m| m.model.linear_rate_axes(m.setup, None)),
        }
    }

    /// Motion with the rotaries held at one state realising `axis`, as
    /// along a constant-axis span. Which inverse branch holds them is not
    /// known here, so the frame is used only where all of them agree.
    pub(super) fn held(machine: Option<MachineAdmissible<'a>>, axis: Unit3) -> Self {
        Self {
            machine,
            joints: machine.and_then(|m| m.model.linear_rate_axes(m.setup, Some(axis))),
        }
    }

    /// Keep this model past the planning borrow, to replay a decision.
    pub(super) fn retain(self, log: &TimingLog) -> RetainedTravel {
        RetainedTravel {
            machine: self.machine.map(|machine| log.machine(machine)),
            joints: self.joints,
        }
    }

    /// Seconds to run `legs` from rest to rest in the same controller mode
    /// as the post: blended within each fed or rapid run unless `exact`.
    /// Without a jerk profile retain the axis-limited block estimate. A
    /// rapid without a profile ceiling or joint velocity runs at `link`.
    pub(super) fn seconds(self, exact: bool, legs: &[Leg], link: f64) -> f64 {
        if let Some(machine) = self.machine {
            let deviation = if exact {
                0.0
            } else {
                machine
                    .model
                    .machine()
                    .controller_blend_mm()
                    .unwrap_or(f64::INFINITY)
            };
            let in_joints: Vec<Leg>;
            let legs = match self.joints {
                Some(rows) => {
                    let joint = |p: [f64; 3]| rows.map(|row| row.dot(Vec3::from_array(p)));
                    in_joints = legs
                        .iter()
                        .map(|&(from, to, feed)| (joint(from), joint(to), feed))
                        .collect();
                    &in_joints
                }
                None => legs,
            };
            // Lowering ends the blend run at each feed/rapid transition.
            let runs = legs.chunk_by(|a, b| (a.2 == Feed::Rapid) == (b.2 == Feed::Rapid));
            let time = runs
                .map(|run| {
                    chipwise_kinematics::jerk_time::polyline_seconds(
                        machine.model,
                        run,
                        deviation,
                        self.joints.is_some(),
                    )
                    .ok()
                    .flatten()
                })
                .sum::<Option<f64>>();
            if let Some(time) = time {
                return time;
            }
        }
        legs.iter()
            .map(|&(from, to, feed)| {
                self.leg_seconds(Vec3::from_array(to) - Vec3::from_array(from), feed, link)
            })
            .sum()
    }

    fn leg_seconds(self, delta: Vec3, feed: Feed, link: f64) -> f64 {
        let length = delta.length();
        if length == 0.0 {
            return 0.0;
        }
        let profile = self.machine.map(|machine| machine.model.machine());
        let rate = match feed {
            Feed::PerMinute(rate) => profile.map_or(rate, |p| rate.min(p.max_feed_mm_min)),
            Feed::Rapid => profile
                .and_then(|p| p.max_rapid_mm_min)
                .unwrap_or(f64::INFINITY),
            Feed::PerRevolution(_) => return f64::INFINITY,
        };
        let mut rates = Rates::default();
        for joint in self.machine.iter().flat_map(|m| m.model.linear()) {
            let share = self
                .joints
                .map_or(length, |rows| rows[joint.name.index()].dot(delta).abs());
            rates.constrain(*joint, share, 0.0);
        }
        let rate = if rate.is_finite() || rates.max_fraction_velocity.is_finite() {
            rate
        } else {
            link
        };
        rates.profile(rate / (60.0 * length)).duration()
    }
}

/// A [Travel] owning its machine.
pub(super) struct RetainedTravel {
    machine: Option<Arc<(MachineModel, Setup)>>,
    joints: Option<[Vec3; 3]>,
}

/// Transfer cost model for prepared paths, with the same corner mode as
/// the linker. Own the setup to replay the comparisons after a feed edit.
pub struct TransferTiming {
    retained: RetainedTravel,
    exact: bool,
}

impl TransferTiming {
    /// Estimate transfers with the rotary axes held at a solution for
    /// `axis`. Use directional joint limits only when every solution agrees.
    pub fn held(model: MachineModel, setup: Setup, axis: Unit3, exact: bool) -> Self {
        let machine = MachineAdmissible {
            model: &model,
            setup: &setup,
        };
        let joints = Travel::held(Some(machine), axis).joints;
        Self {
            retained: RetainedTravel {
                machine: Some(Arc::new((model, setup))),
                joints,
            },
            exact,
        }
    }

    /// Seconds for straight legs in part coordinates. G0 changes
    /// split runs. The fallback is in mm/min for a rapid with no known rate.
    /// Use only for ranking. The chronological audit still decides clearance.
    pub fn seconds(&self, legs: &[Leg], rapid_fallback: f64) -> f64 {
        self.retained
            .travel()
            .seconds(self.exact, legs, rapid_fallback)
    }

    /// Largest distance a rounded right angle can consume on either leg
    /// in the timing model. At 90° the setback equals the radius and
    /// deviation is (√2 − 1) times that radius. The speed limit can only
    /// reduce this estimate, so it remains independent of edits to feeds.
    pub fn right_angle_setback(&self, shorter_leg_mm: f64) -> f64 {
        if self.exact {
            return 0.0;
        }
        let deviation = self
            .retained
            .machine
            .as_ref()
            .and_then(|pair| pair.0.machine().controller_blend_mm())
            .unwrap_or(f64::INFINITY);
        (shorter_leg_mm * 0.5).min(deviation * (std::f64::consts::SQRT_2 + 1.0))
    }
}

impl RetainedTravel {
    pub(super) fn travel(&self) -> Travel<'_> {
        Travel {
            machine: self
                .machine
                .as_deref()
                .map(|(model, setup)| MachineAdmissible { model, setup }),
            joints: self.joints,
        }
    }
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
        let travel = Travel::turning(checks.env.admissible.machine());
        let feeds = checks.job.feeds;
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
        let evaluate = move |travel: Travel<'_>, feeds: MoveFeeds| {
            use MoveKind::{Link, Plunge, Rapid, Retract};
            let shift = if rapid_air { Rapid } else { Link };
            let leg = |a: Vec3, b: Vec3, kind| (a.to_array(), b.to_array(), feeds.for_kind(kind));
            let time = |legs: &[_]| travel.seconds(exact, legs, feeds.link);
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
        let result = evaluate(travel, feeds);
        if let Some(log) = &checks.options.runtime.timing_log
            && checks.options.transfers.between == Between::Quickest
        {
            let order = result.order(Between::Quickest);
            let retained = travel.retain(log);
            log.keep(move |now| evaluate(retained.travel(), now).order(Between::Quickest) == order);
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
    fn transfer_turns_follow_the_post_and_the_machines_corner_cap() {
        let mut profile = chipwise_kinematics::profiles::named("xyz")
            .unwrap()
            .machine()
            .clone();
        profile.controller_blend = None;
        let machine = MachineModel::from_machine(&profile).unwrap();
        let clock = |model, exact| TransferTiming::held(model, Setup::default(), Unit3::Z, exact);
        let automatic = clock(machine.clone(), false);
        let exact = clock(machine.clone(), true);
        assert_eq!(automatic.right_angle_setback(6.), 3.);
        assert_eq!(exact.right_angle_setback(6.), 0.);
        let mut limited = machine;
        limited.set_controller_blend(chipwise_tools::ControllerBlend::Tolerance(0.05));
        let limited = clock(limited, false);
        assert!((limited.right_angle_setback(6.) - 0.120710678118655).abs() < 1e-12);
        assert_eq!(limited.right_angle_setback(0.1), 0.05);
        let feed = Feed::PerMinute(2400.);
        let legs = [
            ([0.; 3], [0., 0., 6.], feed),
            ([0., 0., 6.], [12., 0., 6.], feed),
        ];
        assert!(automatic.seconds(&legs, 2400.) < exact.seconds(&legs, 2400.));
    }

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

    /// X joint speed in mm/s, a tenth of the other joints'.
    const SLOW: f64 = 20.0;
    const LINK: f64 = 3000.0;
    /// Above the profiles' 12000 mm/min, or 200 mm/s, feed ceiling.
    const FAST: Feed = Feed::PerMinute(60_000.0);

    /// A bundled machine with a slow X joint and other changes.
    fn model(name: &str, edit: impl FnOnce(&mut chipwise_tools::Machine)) -> MachineModel {
        let profile = chipwise_kinematics::profiles::named(name).unwrap();
        let mut machine = profile.machine().clone();
        machine.linear_motion.as_mut().unwrap().x.max_velocity = Some(SLOW);
        edit(&mut machine);
        MachineModel::from_machine(&machine).unwrap()
    }

    fn on<'a>(model: &'a MachineModel, setup: &'a Setup) -> Option<MachineAdmissible<'a>> {
        Some(MachineAdmissible { model, setup })
    }

    /// Seconds of one straight leg from the origin.
    fn time(travel: Travel<'_>, to: Vec3, feed: Feed) -> f64 {
        travel.seconds(true, &[([0.0; 3], to.to_array(), feed)], LINK)
    }

    fn near(actual: f64, expected: f64, relative: f64) -> bool {
        (actual / expected - 1.0).abs() <= relative
    }

    /// An indexed trunnion holding the tool tilted in the part's YZ plane
    /// moves its joints as a three-axis machine with the part mounted at
    /// that tilt. Both inverse branches give that frame up to sign. Along
    /// part X only the slow X joint moves, and across the tool in the tilt
    /// plane only Y. Without a held state, as between pieces, the slowest
    /// joint limits every direction.
    #[test]
    fn a_held_indexed_table_times_like_the_same_mount_on_three_axes() {
        use chipwise_geom::glam::{DMat4, DQuat};
        let axis = Vec3::new(0.0, 0.6, 0.8);
        let across = Vec3::new(0.0, 0.8, -0.6);
        let table = model("xyzac-table-table", |_| {});
        let upright = Setup::default();
        let held = Travel::held(on(&table, &upright), Unit3::new(axis).unwrap());
        let rows = held.joints.expect("a held frame");
        // A large translation swallows a unit displacement if directions
        // are reconstructed by differencing transformed positions.
        let mut distant = upright.clone();
        for index in [3, 7, 11] {
            distant.work_from_part[index] = 2.0_f64.powi(55);
        }
        let shifted = Travel::held(on(&table, &distant), Unit3::new(axis).unwrap());
        assert_eq!(shifted.joints, Some(rows));
        assert!((rows[2].dot(axis).abs() - 1.0).abs() < 1e-9, "{rows:?}");

        let linear = model("xyz", |_| {});
        let tilted = DMat4::from_quat(DQuat::from_rotation_arc(axis, Vec3::Z));
        let mounted = Setup {
            work_from_part: tilted.transpose().to_cols_array(),
            ..Setup::default()
        };
        let three = Travel::turning(on(&linear, &mounted));
        let up = axis * 10.0;
        let over = up + (Vec3::X + across) * 150.0;
        let point = |p: Vec3| p.to_array();
        let runs = [
            vec![([0.0; 3], point(Vec3::X * 300.0), FAST)],
            vec![([0.0; 3], point(across * 300.0), FAST)],
            vec![
                ([0.0; 3], point(up), Feed::PerMinute(LINK)),
                (point(up), point(over), Feed::Rapid),
                (point(over), point(over - up), Feed::PerMinute(LINK)),
            ],
        ];
        for run in &runs {
            for exact in [true, false] {
                let (a, b) = (
                    held.seconds(exact, run, LINK),
                    three.seconds(exact, run, LINK),
                );
                assert!(near(a, b, 1e-9), "{a} {b}");
            }
        }
        assert!(near(time(held, Vec3::X * 300.0, FAST), 300.0 / SLOW, 0.02));
        let quick = time(held, across * 300.0, FAST);
        assert!(1.5 < quick && quick < 2.0, "{quick}");

        let turning = Travel::turning(on(&table, &upright));
        assert!(turning.joints.is_none());
        for direction in [Vec3::X, across] {
            let slowest = time(turning, direction * 300.0, FAST);
            assert!(near(slowest, 300.0 / SLOW, 0.02), "{slowest}");
        }
    }

    /// A head turns only the tool, so between pieces, where the rotaries
    /// may turn, its joints still follow the work axes. A table may turn
    /// the part's displacement anywhere. Held about a tool axis that a
    /// table rotary can spin freely, the table's frame stays unknown; held
    /// tilted, a head over a table has one frame up to sign.
    #[test]
    fn only_motion_that_cannot_turn_the_part_keeps_the_joint_frame() {
        let upright = Setup::default();
        let head = model("xyzbc-head-head", |_| {});
        let between = Travel::turning(on(&head, &upright));
        assert!(near(
            time(between, Vec3::X * 300.0, FAST),
            300.0 / SLOW,
            0.02
        ));
        let quick = time(between, Vec3::Y * 300.0, FAST);
        assert!(1.5 < quick && quick < 2.0, "{quick}");

        let table = model("xyzac-table-table", |_| {});
        let between = Travel::turning(on(&table, &upright));
        assert!(near(
            time(between, Vec3::Y * 300.0, FAST),
            300.0 / SLOW,
            0.02
        ));

        assert!(
            Travel::held(on(&table, &upright), Unit3::Z)
                .joints
                .is_none()
        );
        assert!(Travel::held(on(&head, &upright), Unit3::Z).joints.is_some());
        let mixed = model("xyzbc-head-table", |_| {});
        assert!(
            Travel::held(on(&mixed, &upright), Unit3::Z)
                .joints
                .is_none()
        );
        let tilted = Unit3::new(Vec3::new(0.3, -0.4, 0.8)).unwrap();
        assert!(Travel::held(on(&mixed, &upright), tilted).joints.is_some());
    }

    /// Without jerk the block estimate keeps the feed ceiling and each
    /// joint's own share. Without accelerations it runs at constant speed.
    /// Without joint velocities or a rapid ceiling a rapid runs at the link
    /// feed, as without a machine, where every leg runs at its feed.
    #[test]
    fn missing_limits_fall_back_to_what_is_known() {
        let upright = Setup::default();
        let along = |travel, direction: Vec3, feed| time(travel, direction * 300.0, feed);
        let no_jerk = model("xyz", |m| m.max_jerk_mm_s3 = None);
        let travel = Travel::turning(on(&no_jerk, &upright));
        // Trapezoids with 1000 mm/s² ramps: 300 / v + v / 1000.
        assert!(near(along(travel, Vec3::X, FAST), 15.02, 1e-9));
        assert!(near(along(travel, Vec3::Y, FAST), 1.7, 1e-9));

        let unramped = |m: &mut chipwise_tools::Machine| {
            m.max_jerk_mm_s3 = None;
            let motion = m.linear_motion.as_mut().unwrap();
            for axis in [&mut motion.x, &mut motion.y, &mut motion.z] {
                axis.max_acceleration = None;
            }
        };
        let constant = model("xyz", unramped);
        let travel = Travel::turning(on(&constant, &upright));
        assert!(near(along(travel, Vec3::X, FAST), 15.0, 1e-9));
        assert!(near(along(travel, Vec3::Y, FAST), 1.5, 1e-9));

        let unlimited = |m: &mut chipwise_tools::Machine| {
            m.max_rapid_mm_min = None;
            let motion = m.linear_motion.as_mut().unwrap();
            for axis in [&mut motion.x, &mut motion.y, &mut motion.z] {
                axis.max_velocity = None;
            }
        };
        let bare = model("xyz", |m| {
            unramped(m);
            unlimited(m);
        });
        let travel = Travel::turning(on(&bare, &upright));
        assert!(near(along(travel, Vec3::Y, Feed::Rapid), 6.0, 1e-9));
        assert!(near(along(travel, Vec3::Y, FAST), 1.5, 1e-9));
        // With jerk, a rapid without any ceiling leaves the jerk estimate
        // for the block estimate at the link feed, ramped.
        let jerk_only = model("xyz", unlimited);
        let travel = Travel::turning(on(&jerk_only, &upright));
        assert!(near(along(travel, Vec3::Y, Feed::Rapid), 6.05, 1e-9));

        let travel = Travel::turning(None);
        assert!(near(along(travel, Vec3::Y, FAST), 0.3, 1e-9));
        assert!(near(along(travel, Vec3::Y, Feed::Rapid), 6.0, 1e-9));
    }

    /// A decision replayed through a timing log times its legs on the
    /// same model and frame as planning afresh.
    #[test]
    fn a_retained_travel_times_as_a_fresh_one() {
        let upright = Setup::default();
        let tilted = Unit3::new(Vec3::new(0.0, 0.6, 0.8)).unwrap();
        let models =
            ["xyz", "xyzac-table-table", "xyzbc-head-head"].map(|name| model(name, |_| {}));
        let run = [
            ([0.0; 3], [0.0, 0.0, 5.0], Feed::PerMinute(LINK)),
            ([0.0, 0.0, 5.0], [80.0, -30.0, 5.0], Feed::Rapid),
            (
                [80.0, -30.0, 5.0],
                [80.0, -30.0, 0.0],
                Feed::PerMinute(500.0),
            ),
        ];
        let mut travels = vec![Travel::turning(None)];
        for model in &models {
            travels.push(Travel::turning(on(model, &upright)));
            travels.push(Travel::held(on(model, &upright), tilted));
        }
        for travel in travels {
            let log = TimingLog::new(MoveFeeds {
                cut: 1.0,
                lead: 1.0,
                plunge: 1.0,
                ramp: 1.0,
                retract: 1.0,
                link: LINK,
                rapid: None,
            });
            let retained = travel.retain(&log);
            for exact in [true, false] {
                assert_eq!(
                    retained.travel().seconds(exact, &run, LINK),
                    travel.seconds(exact, &run, LINK)
                );
            }
        }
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
