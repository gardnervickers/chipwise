use chipwise_ops_rotary::wrapped::WrapError;

use super::{
    super::{
        Passed,
        compare::{compare, equivalent, seated},
        twins::{CYCLIC, compensated},
    },
    *,
};

/// Part frames materially different from a bar's own: clocked about
/// its rotary, so the axis stays and the seam turns; with the part axes
/// permuted exactly, so the rotary lies along another of them; and
/// turned about no part axis and shifted.
fn transforms(frame: &WrapFrame) -> [(&'static str, Twin); 3] {
    let twin = |rotation, shift| Rigid::from_rotation_translation(rotation, shift).unwrap();
    let origin = frame.origin();
    let clock = DQuat::from_axis_angle(frame.axis().get(), 50.0_f64.to_radians());
    let oblique = DQuat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    [
        ("clocked", twin(clock, origin - clock * origin)),
        ("cyclic", twin(CYCLIC, Vec3::ZERO)),
        ("oblique", twin(oblique, Vec3::new(12.5, -7.25, 3.0))),
    ]
}

/// The cases a strategy's claims say pass: every mode on a passing cell,
/// and each mode named passing on a cell whose modes differ.
fn passing(strategy: Strategy) -> Vec<(AxisMode, Machine, &'static Mode)> {
    let mut cases = Vec::new();
    for &(chart, axis, machine, expect) in strategy.claims() {
        for mode in modes(strategy) {
            let passes = match expect {
                Expect::Pass => true,
                Expect::Modes(each) => each.contains(&(mode.name, Expect::Pass)),
                Expect::RefuseCode(_) => false,
            };
            // The matrix fails a claim on any other chart.
            if chart == ChartKind::Cylinder && passes {
                cases.push((axis, machine, mode));
            }
        }
    }
    cases
}

/// Plan and lower one mode on `bar`, held in its chuck, on `setup`.
fn plan(
    axis: AxisMode,
    mode: &Mode,
    bar: &Bar,
    machine: &MachineModel,
    setup: &Setup,
    tolerance: ToleranceBudget,
) -> Result<Passed, String> {
    let bvh = Bvh::new(&bar.part);
    let fixtures = [FixtureMesh {
        name: "chuck",
        mesh: &bar.chuck,
        clearance_mm: 0.1,
        retract_over: false,
    }];
    let probe = bar.probe(axis, &bvh, &fixtures, machine, setup, tolerance);
    match observe_mode(probe, bar, mode) {
        Observation::Pass(passed) => Ok(*passed),
        observation => Err(observation.detail()),
    }
}

/// The rotary that carries the part, as the machine reads it through the
/// twin's mounting, is the reference's moved with the part frame: the
/// bar sits on the table exactly as before. A machine without one has
/// nothing to hold.
fn same_part_rotary(
    machine: &MachineModel,
    (reference, setup): (&Bar, &Setup),
    (twin, mounted): (&Bar, &Mounted<'_>),
) -> Result<(), String> {
    let rotary = |bar: &Bar, setup| WrapFrame::about_part_rotary(machine, setup, BAR, bar.seam);
    let (before, after) = match (rotary(reference, setup), rotary(twin, mounted.setup)) {
        (Err(WrapError::NoPartRotary), Err(WrapError::NoPartRotary)) => return Ok(()),
        (Ok(before), Ok(after)) => (before, after),
        (before, after) => {
            return Err(format!(
                "part rotary: reference {:?}, twin {:?}",
                before.map(|frame| frame.axis()),
                after.map(|frame| frame.axis())
            ));
        }
    };
    let along = after.axis().get();
    let turned = mounted
        .twin
        .apply_vec(VecIn::new(before.axis().get()))
        .into_inner();
    let pivot = mounted
        .twin
        .apply_point(PointIn::new(before.origin()))
        .into_inner();
    let tilt = along.distance(turned);
    let off = (after.origin() - pivot).cross(along).length();
    if tilt > 1e-9 || off > 1e-9 * (1.0 + pivot.length()) {
        return Err(format!(
            "the twin's part rotary is off the reference's by {tilt:.3e} rad and {off:.3e} mm"
        ));
    }
    Ok(())
}

/// A twin's transform and the mounting turned back for it.
struct Mounted<'a> {
    twin: &'a Twin,
    setup: &'a Setup,
}

/// One twin of a case: the case's bar moved by `twin`, mounted back
/// onto the reference's part rotary, and planned.
fn plan_twin(
    (strategy, axis, mode): (Strategy, AxisMode, &Mode),
    machine: Machine,
    twin: &Twin,
    tolerance: ToleranceBudget,
) -> Result<Passed, String> {
    let setup = Setup::default();
    let model = profiles::named(machine.profile()).unwrap();
    let bar = Bar::new(strategy, &model, &setup, tolerance);
    let moved = bar.moved(twin, tolerance);
    let mounted = compensated(&setup, twin);
    let twinned = Mounted {
        twin,
        setup: &mounted,
    };
    same_part_rotary(&model, (&bar, &setup), (&moved, &twinned))?;
    plan(axis, mode, &moved, &model, &mounted, tolerance)
}

/// Why each twin of one passing case departs from its reference. Each
/// twin plans on its own thread beside the reference.
fn twin_failures(
    (strategy, axis, mode): (Strategy, AxisMode, &'static Mode),
    machine: Machine,
    tolerance: ToleranceBudget,
) -> Vec<String> {
    let setup = Setup::default();
    let model = profiles::named(machine.profile()).unwrap();
    let bar = Bar::new(strategy, &model, &setup, tolerance);
    std::thread::scope(|scope| {
        let running = transforms(&bar.frame).map(|(name, twin)| {
            let case = (strategy, axis, mode);
            let planned = scope.spawn(move || plan_twin(case, machine, &twin, tolerance));
            (name, twin, planned)
        });
        let reference = plan(axis, mode, &bar, &model, &setup, tolerance);
        let mut failures = Vec::new();
        if let Err(detail) = &reference {
            failures.push(format!("reference: {detail}"));
        }
        for (name, twin, planned) in running {
            // A missing reference is already reported; still report the twin's own failure.
            let outcome = planned
                .join()
                .unwrap_or_else(|payload| Err(format!("panic: {}", panic_message(payload))))
                .and_then(|planned| {
                    reference.as_ref().map_or(Ok(()), |reference| {
                        equivalent(reference, &planned, &twin, &model)
                    })
                });
            failures.extend(outcome.err().map(|detail| format!("{name}: {detail}")));
        }
        failures
    })
}

/// Every passing case of `strategy`, each on its own thread, twinned
/// three ways.
fn assert_twins_cut_the_same_work(strategy: Strategy) {
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    let cases = passing(strategy);
    assert!(!cases.is_empty(), "{strategy:?}: no passing claim to twin");
    let failures: Vec<_> = std::thread::scope(|scope| {
        let running: Vec<_> = cases
            .iter()
            .map(|&(axis, machine, mode)| {
                let case = format!("{strategy:?} {axis:?} {machine:?} {}", mode.name);
                let twins =
                    scope.spawn(move || twin_failures((strategy, axis, mode), machine, tolerance));
                (case, twins)
            })
            .collect();
        running
            .into_iter()
            .flat_map(|(case, twins)| {
                let found = twins
                    .join()
                    .unwrap_or_else(|payload| vec![format!("panic: {}", panic_message(payload))]);
                found
                    .into_iter()
                    .map(move |failure| format!("{case}: {failure}"))
            })
            .collect()
    });
    eprintln!("{strategy:?}: {} cases twinned three ways", cases.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// One twin test for each rotary strategy, so they run side by side, and the
// list of the strategies they cover: a strategy cannot be listed without
// its test.
macro_rules! strategy_twins {
    ($($test:ident => $strategy:ident,)+) => {
        pub(super) const TWINNED: &[Strategy] = &[$(Strategy::$strategy),+];

        $(
            #[test]
            fn $test() {
                assert_twins_cut_the_same_work(Strategy::$strategy);
            }
        )+
    };
}

strategy_twins! {
    wrapped_pocket_twins_cut_the_same_work => WrappedPocket,
    wrapped_trace_twins_cut_the_same_work => WrappedTrace,
    rotary_rough_twins_cut_the_same_work => RotaryRough,
    rotary_finish_twins_cut_the_same_work => RotaryFinish,
}

#[test]
fn every_rotary_strategy_has_twins() {
    assert_eq!(TWINNED.to_vec(), in_domain(Domain::Rotary));
}

/// Two twins that are not the same work, each on every rotary
/// strategy's first passing case on a machine whose rotary carries the
/// bar. Clocked about the rotary with its seam left behind, the cuts
/// land a fifty degree turn round the bar from where they belong.
/// Clocked with its mounting left as it was, the bar is turned on the
/// table, so the seated mounting and the lowered rotary motion depart
/// by that turn. Each is measured, not only refused, so planning's own
/// small departures cannot stand in for it.
#[test]
fn twins_that_are_not_the_same_work_are_caught() {
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    let setup = Setup::default();
    for strategy in in_domain(Domain::Rotary) {
        let (axis, machine, mode) = passing(strategy)
            .into_iter()
            .find(|(_, machine, _)| *machine != Machine::Xyz)
            .unwrap_or_else(|| panic!("{strategy:?}: no passing case on a rotary"));
        let context = format!("{strategy:?} {axis:?} {machine:?} {}", mode.name);
        let machine = profiles::named(machine.profile()).unwrap();
        let bar = Bar::new(strategy, &machine, &setup, tolerance);
        let reference = plan(axis, mode, &bar, &machine, &setup, tolerance)
            .unwrap_or_else(|detail| panic!("{context}: reference: {detail}"));
        let (_, clocked) = transforms(&bar.frame)[0];
        let moved = bar.moved(&clocked, tolerance);
        let mounted = compensated(&setup, &clocked);

        let behind = Bar {
            frame: WrapFrame::on_cylinder(
                moved.frame.origin(),
                moved.frame.axis(),
                moved.frame.radius(),
                bar.seam,
            )
            .unwrap(),
            seam: bar.seam,
            ..bar.moved(&clocked, tolerance)
        };
        let twin = plan(axis, mode, &behind, &machine, &mounted, tolerance)
            .unwrap_or_else(|detail| panic!("{context}: seam behind: {detail}"));
        assert!(equivalent(&reference, &twin, &clocked, &machine).is_err());
        assert!(compare(&reference.lowered, &twin.lowered, &clocked).is_err());
        // Only the seam stayed behind; the mounting was turned back.
        seated(&reference.seated, &twin.seated, &clocked)
            .unwrap_or_else(|error| panic!("{context}: seam behind: {error}"));
        let (a, b) = (cutting_poses(&reference.path), cutting_poses(&twin.path));
        let farthest = if a.len() == b.len() {
            a.iter()
                .zip(&b)
                .map(|((p, _), (q, _))| {
                    clocked
                        .apply_point(PointIn::new(*p))
                        .into_inner()
                        .distance(*q)
                })
                .fold(0.0, f64::max)
        } else {
            f64::INFINITY
        };
        assert!(
            farthest > 1.0,
            "{context}: seam behind moved cuts {farthest} mm"
        );

        let twin = plan(axis, mode, &moved, &machine, &setup, tolerance)
            .unwrap_or_else(|detail| panic!("{context}: mounting left: {detail}"));
        assert!(equivalent(&reference, &twin, &clocked, &machine).is_err());
        assert!(seated(&reference.seated, &twin.seated, &clocked).is_err());
        assert!(compare(&reference.lowered, &twin.lowered, &clocked).is_err());
        let turned = reference
            .lowered
            .moves()
            .zip(twin.lowered.moves())
            .flat_map(|(a, b)| (3..6).map(move |slot| (a.from[slot] - b.from[slot]).abs()))
            .fold(0.0, f64::max);
        assert!(
            turned > 1.0,
            "{context}: mounting left turned a rotary {turned} degrees"
        );
    }
}
