//! Each toolpath of a setup is lowered from the state the toolpath before
//! it leaves and is kept under the content of its inputs. A run that
//! reuses kept toolpaths posts and replays byte for byte what a run that
//! reuses nothing does, after an edit to the first toolpath too.

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl,
    post::post_setup_for_replay,
    replay::{Replay, ReplayInput, ReplayMemo},
};
use chipwise_cam::{Planned, ValidatedToolpath};
use chipwise_toolpath::{Feed, MachineEvent, OpId, Span, Toolpath};
use serde_json::json;
use std::{collections::BTreeMap, sync::atomic::AtomicBool};

const FACE: &str = "47c64c77-c46b-4f1d-94c1-b5fe700bb133";
const SECOND: &str = "second-face";
const THIRD: &str = "third-face";
const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");

/// The facing toolpath of a cube, run three times as three operations.
fn three_facings(machine: &str) -> (Document, Planned) {
    let job: Job = serde_json::from_value(json!({
        "machine": machine, "material":"aluminum", "workholding":"none",
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
            "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
            "origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":FACE,"setup":"top","kind":"facing","enabled":true,
            "targets":{},"overrides":{"tool":"em4"}}]
    }))
    .unwrap();
    let document = Document::new(Part::from_step(CUBE).unwrap(), job);
    let plan = Engine::new(EngineOptions::default())
        .plan(&document, &PlanControl::default())
        .unwrap();
    let planned = plan.planned();
    let face = planned.programs[0].toolpaths[0].clone();
    let limits = planned.programs[0].toolpaths.options()[0];
    let paths = [FACE, SECOND, THIRD].map(|id| {
        let path = Toolpath {
            op: OpId(id.into()),
            ..face.clone()
        };
        ValidatedToolpath::restore(path, &limits).unwrap()
    });
    let mut chain = planned.with_toolpaths(BTreeMap::from([(
        "top".into(),
        paths.into_iter().collect(),
    )]));
    let operation = chain.job.operations[0].clone();
    for id in [SECOND, THIRD] {
        let mut copy = operation.clone();
        copy.id = id.into();
        chain.job.operations.push(copy);
    }
    (document, chain)
}

/// Scale every programmed feed of a toolpath, which leaves its geometry.
fn slower(path: &mut Toolpath) {
    let slow = |feed: &mut Feed| {
        if let Feed::PerMinute(rate) = feed {
            *rate *= 0.5;
        }
    };
    for span in &mut path.spans {
        match span {
            Span::ConstantAxis { moves, .. } => moves.iter_mut().for_each(|m| slow(&mut m.feed)),
            Span::Spline { feed, .. } => slow(feed),
            Span::Simultaneous { samples, .. } => {
                samples.iter_mut().for_each(|s| slow(&mut s.feed))
            }
            _ => {}
        }
    }
}

/// A toolpath's spindle speed, which the toolpath after it is entered with.
fn respin(path: &mut Toolpath) {
    let spindle = path.spans.iter_mut().find_map(|span| match span {
        Span::Event(MachineEvent::Spindle { rpm, .. }) => Some(rpm),
        _ => None,
    });
    *spindle.expect("the facing toolpath starts its spindle") *= 0.75;
}

/// Edit the first toolpath of the setup and publish it again under the
/// limits it passed.
fn edit_first(planned: &mut Planned, edit: fn(&mut Toolpath)) {
    let paths = &mut planned.programs[0].toolpaths;
    let limits = paths.options().to_vec();
    let mut edited = paths.to_vec();
    edit(&mut edited[0]);
    *paths = edited
        .into_iter()
        .zip(&limits)
        .map(|(path, limits)| ValidatedToolpath::restore(path, limits).unwrap())
        .collect();
}

/// The posted NC and the replay's report, and how many toolpaths the
/// posting took from the store and lowered.
fn replay(
    part: &chipwise_cam::Part,
    planned: &Planned,
    memo: Option<&ReplayMemo>,
) -> (Vec<u8>, [usize; 2]) {
    let names = BTreeMap::new();
    let canceled = AtomicBool::new(false);
    let program = &planned.programs[0];
    let counts = || memo.map_or((0, 0), ReplayMemo::lowering_counts);
    let before = counts();
    let posted = post_setup_for_replay(part, planned, program, &names, &canceled, memo)
        .unwrap()
        .0;
    let after = counts();
    let lowered = [after.0 - before.0, after.1 - before.1];
    let replay = Replay::build(ReplayInput {
        setup: "top",
        part,
        planned,
        operation_names: &names,
        previous: None,
        memo,
        canceled: &canceled,
        timing: &|_, _| {},
    })
    .unwrap();
    assert!(replay.program.is_some(), "the chain posts");
    let evidence = json!([
        posted.text,
        replay.program,
        replay.program_findings,
        replay.stock_findings,
        replay.stock.summary,
        replay.ops,
        replay.machine_total,
        replay.machine_ops,
        chipwise_sim::playback::segments(
            &replay.motion.moves,
            &chipwise_sim::playback::joint_names(replay.machine.as_ref())
        ),
        replay.motion.findings,
        replay.motion.total,
    ]);
    (serde_json::to_vec(&evidence).unwrap(), lowered)
}

/// Replay with the shared store and without one, compare the bytes, and
/// count the toolpaths the posting reused and lowered.
fn compare(part: &chipwise_cam::Part, planned: &Planned, memo: &ReplayMemo) -> [usize; 2] {
    let (fresh, _) = replay(part, planned, None);
    let (warm, counts) = replay(part, planned, Some(memo));
    assert!(
        fresh == warm,
        "a run reusing toolpaths differs from a fresh run"
    );
    counts
}

fn check_chain(machine: &str, indexed: bool) {
    let (document, mut planned) = three_facings(machine);
    let part = document.part().inner();
    if indexed {
        let program = &mut planned.programs[0];
        for id in [FACE, SECOND, THIRD] {
            program.rotary_indexes.insert(id.into(), [0.0; 6]);
        }
    }
    let memo = ReplayMemo::default();
    let enabled = memo.is_enabled();
    let expect = |counts: [usize; 2], reused: usize| {
        if enabled {
            assert_eq!(counts, [reused, 3 - reused], "{machine}");
        }
    };
    expect(compare(part, &planned, &memo), 0);
    expect(compare(part, &planned, &memo), 3);

    // A slower first toolpath ends where it did: the two after it are kept
    // and joined on its later clock.
    edit_first(&mut planned, slower);
    let decoded = memo.trace_stats()["decoded_stretch"].hits;
    let posted = memo.trace_stats()["posted_stretch"].hits;
    let checked = memo.trace_stats()["clearance_findings"].hits;
    expect(compare(part, &planned, &memo), 2);
    // The third toolpath decodes as before, and its clearance findings
    // are kept.
    if enabled {
        assert!(memo.trace_stats()["clearance_findings"].hits > checked);
    }
    // The third toolpath is posted from the state the second leaves, as
    // before, and its posted stretch is kept.
    if enabled {
        assert!(memo.trace_stats()["posted_stretch"].hits > posted);
    }
    // The posted program changes in the first operation, and in the
    // second's first feed word, which the slower feed no longer leaves
    // modal: the third operation's stretch decodes as before.
    if enabled {
        assert!(memo.trace_stats()["decoded_stretch"].hits > decoded);
    }

    // A slower spindle on the first toolpath changes what the second is
    // entered with. The second starts its own spindle, so the third is
    // entered as before.
    edit_first(&mut planned, respin);
    expect(compare(part, &planned, &memo), 1);
}

#[test]
fn a_mill_chain_reuses_the_toolpaths_after_an_edit_and_matches_fresh() {
    check_chain("generic-vmc-linuxcnc", false);
}

#[test]
fn an_indexed_chain_reuses_the_toolpaths_after_an_edit_and_matches_fresh() {
    check_chain("pm728vt", true);
}
