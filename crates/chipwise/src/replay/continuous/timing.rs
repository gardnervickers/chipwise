//! Timing may change the location on the replay clock of a proved event.
use super::*;
use crate::{Document, Engine, EngineOptions, Job};
use chipwise_cutter::CutterShape;
use chipwise_gcode::contract::MachineConfig;
use chipwise_sim::motion::decode_with_tools;

#[test]
fn posted_contact_uses_the_current_clock_and_rounded_geometry() {
    let job:Job=serde_json::from_value(serde_json::json!({
        "machine":"pm728vt", "material":"aluminum", "workholding":"none",
        "setups":[{"id":"top","work_offset":"G54",
            "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
            "origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":"47c64c77-c46b-4f1d-94c1-b5fe700bb133","setup":"top","kind":"facing","enabled":true,
            "targets":{},"overrides":{"tool":"em4"}}]
    })).unwrap();
    let part = crate::Part::from_step(include_bytes!(
        "../../../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let doc = Document::new(part, job);
    let plan = Engine::new(EngineOptions::default())
        .plan(&doc, &Default::default())
        .unwrap();
    let planned = plan.planned();
    let part = doc.part().inner();
    let program = &planned.programs[0];
    let frame = crate::frame::setup_frame(planned, Some("top")).unwrap();
    let lowered =
        crate::program::PlaybackProgram::build(part, planned, program, None, None, false).unwrap();
    let machine = lowered
        .setup
        .lowering
        .machine
        .kinematics(&Setup::default())
        .unwrap();
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let x = stock.min[0];
    let tools = [Tool::from_shape(1, CutterShape::Flat { diameter: 1. }, 2., 3., 1., &[]).unwrap()];
    let canceled = AtomicBool::new(false);
    let run = |feed, z: f64, cache: Option<&Audits>| {
        let mut config = MachineConfig {
            initial_machine_xyz: [x - 4., 5., z],
            initial_tool: Some(1),
            ..Default::default()
        };
        config.work_offsets.insert("G54".into(), [0.; 3]);
        let text = format!(
            "G21 G90 G94 G17 G54 G61.1\nG1 X{} F{feed}\nG0 X{}\nM30\n",
            x - 2.,
            x + 3.
        );
        let motion = Arc::new(decode_with_tools(
            &text,
            &config,
            machine.as_ref(),
            &[],
            None,
            &Default::default(),
        ));
        assert_eq!(motion.moves.len(), 2, "{:?}", motion.findings);
        let source = Stage {
            part,
            planned,
            program,
            frame,
            lowered: &lowered.setup,
            motion: &motion,
            tools: &tools,
            published: None,
            posted: input_key(&text),
            labels: input_key(&"top"),
            identity: Some(&text),
            complete: true,
            prior: None,
        }
        .source(&canceled, None)
        .unwrap();
        let (audit, pending) = source.check(cache, &canceled).unwrap();
        if let Some(p) = pending {
            p.publish(&audit, &canceled).unwrap();
        }
        let context = chipwise_verify::Context {
            setup: Some("top"),
            ops: &source.ops,
            tolerance: 0.1,
            mesh_deflection: 0.,
            excess: false,
        };
        let mut findings = Vec::new();
        audit.extend_findings(&motion.moves, &context, &mut findings);
        (
            source.key.unwrap(),
            source.audit_key.unwrap(),
            audit,
            findings.first().and_then(|f| f.t),
            motion.total,
        )
    };
    let cache = Audits::default();
    // The same low rapid follows a faster approach. Stock starts a tenth
    // of a micron above the tip, then the sibling clears by that amount.
    let low = stock.max[2] - 0.0001;
    let slow = run(100, low, Some(&cache));
    let fast = run(200, low, Some(&cache));
    let fresh = run(200, low, None);
    assert_eq!(fast.2.contacts, 1, "{:?}", fast.2);
    assert_eq!(slow.1, fast.1);
    assert_ne!(slow.0, fast.0);
    assert_eq!(fast.0, fresh.0);
    assert_eq!(fast.2.issues, fresh.2.issues);
    assert!(fast.3.unwrap() < slow.3.unwrap());
    assert_eq!(fast.3, fresh.3);
    let high = run(200, stock.max[2] + 0.0001, Some(&cache));
    assert_eq!(fast.4, high.4);
    assert_ne!(fast.1, high.1);
    assert!(high.2.is_clear(), "{:?}", high.2);
    if chipwise_cam::traces::reuse_enabled() {
        assert_eq!((cache.stats().hits, cache.stats().key_misses), (1, 2));
    }
}
