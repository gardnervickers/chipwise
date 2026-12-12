use chipwise::{post::post_setup_for_replay, replay::ReplayMemo};
use chipwise_cam::{Part, Planned, SetupProgram, ValidatedToolpath};
use chipwise_toolpath::{MachineEvent, Span};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) fn check(part: &Part, planned: &Planned) {
    let memo = ReplayMemo::default();
    let cancel = AtomicBool::new(false);
    let post = |program: &SetupProgram, label: &str, memo| {
        let id = &program.toolpaths[0].op.0;
        post_setup_for_replay(
            part,
            planned,
            program,
            &BTreeMap::from([(id.clone(), label.into())]),
            &cancel,
            memo,
        )
        .map(|(posted, _)| posted)
    };
    let program = &planned.programs[0];
    let fresh = post(program, "original", None).unwrap();
    let first = post(program, "original", Some(&memo)).unwrap();
    assert_eq!(first.text.as_bytes(), fresh.text.as_bytes());
    let before = memo.trace_stats()["posting"].hits;
    assert_eq!(
        post(program, "original", Some(&memo)).unwrap().text,
        first.text
    );
    assert_eq!(
        memo.trace_stats()["posting"].hits - before,
        u64::from(memo.is_enabled())
    );
    let renamed = post(program, "renamed", Some(&memo)).unwrap();
    assert_ne!(first.text, renamed.text);
    assert_eq!(renamed.text, post(program, "renamed", None).unwrap().text);

    let mut edited = program.clone();
    let limits = edited.toolpaths.options().to_vec();
    let mut paths = edited.toolpaths.to_vec();
    paths[0]
        .spans
        .push(Span::Event(MachineEvent::Dwell { seconds: 1.125 }));
    edited.toolpaths = paths
        .into_iter()
        .zip(&limits)
        .map(|(path, limits)| ValidatedToolpath::restore(path, limits).unwrap())
        .collect();
    let dwell = post(&edited, "original", Some(&memo)).unwrap();
    assert_ne!(first.text, dwell.text);
    assert_eq!(dwell.text, post(&edited, "original", None).unwrap().text);
    let before = memo.trace_stats()["posting"].hits;
    assert_eq!(
        post(program, "original", Some(&memo)).unwrap().text,
        first.text
    );
    assert_eq!(
        memo.trace_stats()["posting"].hits - before,
        u64::from(memo.is_enabled())
    );

    // Even a caller which holds an old verified lowering must obtain the
    // edited program’s freshly checked motion before it can emit NC.
    let names = BTreeMap::new();
    let (_, previous) =
        post_setup_for_replay(part, planned, program, &names, &cancel, Some(&memo)).unwrap();
    let dialect = chipwise::post::lookup(&planned.job.postprocessor).unwrap();
    let options = chipwise::post::tcp_options(planned, None).unwrap();
    let export = |prior| {
        chipwise::post::post_setup_reusing(
            part,
            planned,
            &edited,
            dialect.as_ref(),
            &options,
            chipwise::post::PostHeader {
                number: 1001,
                comment: None,
                operation_names: &names,
            },
            prior,
        )
        .unwrap()
    };
    assert_eq!(export(Some(&previous)).text, export(None).text);
    cancel.store(true, Ordering::Relaxed);
    assert!(post(program, "original", Some(&memo)).is_err());
}
