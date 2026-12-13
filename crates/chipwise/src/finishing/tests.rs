//! A prepared finish replayed through same-named host machines that differ
//! only in a limit the authored feeds, timing and NC never reach.
use super::*;
use crate::{
    Engine, EngineOptions, Job, Part, PlanControl, SimControl,
    machines::{self, MachineModel},
};
use chipwise_tools::Machine;
use serde_json::{Value, json};

const PREP: &str = "34a5c521-5b8e-42d0-bfaf-05c421dce610";
const FINISH: &str = "47c64c77-c46b-4f1d-94c1-b5fe700bb133";
const HOST: &str = "host-mill";

fn operation(id: &str, stepover: f64, leave: f64) -> Value {
    json!({"id":id,"setup":"top","kind":OpKind::ParallelFinish.as_str(),"enabled":true,
      "targets":{"faces":[0]},
      "overrides":{"tool":"bm6","stepover_mm":stepover,"pass_angle_deg":0.,"feed_mm_min":235.,
        "plunge_mm_min":20.,"ramp_mm_min":20.,"spindle_rpm":4000.,"stock_to_leave_mm":leave}})
}

fn job() -> Job {
    let mut job: Job = serde_json::from_value(json!({
        "machine":HOST,"material":"aluminum","workholding":"none",
        "stock":{"kind":"relative","xMin":0.,"xMax":0.,"yMin":0.,"yMax":0.,"zMin":0.,"zMax":0.02},
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
          "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},"origin":{"custom":[0.,0.,0.]}}],
        "operations":[operation(PREP, 0.45, 0.1), operation(FINISH, 0.22, 0.002)]
    }))
    .unwrap();
    job.finish_tolerance_mm = 0.025;
    job.post_options.path_mode = chipwise_post::PathMode::Exact;
    job
}

/// A fresh engine whose catalog holds the bundled XYZ model renamed, at `power` kW.
fn engine(power: f64) -> Engine {
    let mut machine = chipwise_kinematics::profiles::named("xyz")
        .unwrap()
        .machine()
        .clone();
    machine.name = HOST.into();
    machine.spindle_power_kw = power;
    let mut options = EngineOptions::default();
    options.machines =
        machines::catalog(vec![MachineModel::from_machine(&machine).unwrap()]).unwrap();
    Engine::new(options)
}

fn replay(doc: &Document, engine: Engine, check_inputs: bool) -> (PreparedFinish, String, Machine) {
    let mut control = PlanControl::default();
    control.record_stock = true;
    let plan = engine.plan(doc, &control).unwrap();
    let verification = engine.verify(doc, &plan, &SimControl::default()).unwrap();
    let setup = &verification.setups()[0];
    assert!(setup.posted() && setup.stock_chain_complete());
    if let Some(finding) = verification
        .findings()
        .chain(plan.planning_findings())
        .next()
    {
        panic!("unresolved replay finding {}", finding.text());
    }
    assert!(plan.retained_contacts().next().is_none());
    let text = replay_text(doc.part(), &plan, &verification.setups()[0]).unwrap();
    if check_inputs {
        changed_inputs(doc, &plan, setup);
    }
    let finish =
        PreparedFinish::capture(doc, &plan, &verification, FINISH, Assessment::Unmeasured).unwrap();
    (
        finish,
        text,
        plan.job().machine_definition().unwrap().clone(),
    )
}

fn changed_inputs(doc: &Document, plan: &Plan, simulation: &crate::Simulation) {
    let [program] = plan.planned().programs.as_slice() else {
        panic!("one setup required")
    };
    let setup = simulation.replay().lowering.as_ref().unwrap().setup();
    let baseline = conditions(plan, program, setup).unwrap();
    let mut changed = program.clone();
    changed.allowances.insert(FINISH.into(), 0.5);
    assert_ne!(baseline, conditions(plan, &changed, setup).unwrap());
    let mut changed = program.clone();
    changed.rotary_indexes.insert(FINISH.into(), [0.; 6]);
    assert_ne!(baseline, conditions(plan, &changed, setup).unwrap());
    // Exercise setup mismatches on a private lowering without mutating
    // either the verification or the job.
    let mut local =
        crate::program::LoweredSetup::build(doc.part().inner(), plan.planned(), program, None)
            .unwrap();
    // Body meshes remain identical while mount or clearance changes.
    let model = chipwise_kinematics::profiles::named("xyz").unwrap();
    local.lowering.machine = model.clone();
    let original = conditions(plan, program, &local).unwrap();
    for (field, value) in [("mount", json!("X")), ("clearance_mm", json!(1.))] {
        let mut changed = json!(model.machine());
        changed["bodies"][0][field] = value;
        local.lowering.machine =
            MachineModel::from_machine(&serde_json::from_value(changed).unwrap()).unwrap();
        assert_ne!(original, conditions(plan, program, &local).unwrap());
    }
    local.lowering.machine = model;
    let id = &program.toolpaths[0].tool.0;
    local.assignments.get_mut(id).unwrap().length_register += 1;
    assert_ne!(original, conditions(plan, program, &local).unwrap());
    local.assignments.get_mut(id).unwrap().length_register -= 1;
    assert_eq!(original, conditions(plan, program, &local).unwrap());
    local.definitions.get_mut(id).unwrap().geometry.diameter = Some(5.);
    assert_ne!(original, conditions(plan, program, &local).unwrap());
    let holder_id = "trial-holder".to_string();
    local.definitions.get_mut(id).unwrap().holder =
        Some(chipwise_tools::HolderRef::Id(holder_id.clone()));
    assert!(conditions(plan, program, &local).is_none());
    local.library.holders.push(chipwise_tools::Holder {
        id: holder_id,
        gauge_length: Some(32.),
        ..Default::default()
    });
    let seated = conditions(plan, program, &local).unwrap();
    local.library.holders.last_mut().unwrap().gauge_length = Some(34.);
    assert_ne!(seated, conditions(plan, program, &local).unwrap());
    local.assemblies.remove(id);
    assert!(conditions(plan, program, &local).is_none());
}

#[test]
fn same_named_machine_catalogs_are_not_comparable_preparation() {
    let part =
        Part::from_step(include_bytes!("../../../../cam/fixtures/coupons/bank.step")).unwrap();
    let doc = Document::new(part, job());
    let power = chipwise_kinematics::profiles::named("xyz")
        .unwrap()
        .machine()
        .spindle_power_kw;
    let (a, a_nc, a_machine) = replay(&doc, engine(power), true);
    let (b, b_nc, b_machine) = replay(&doc, engine(2. * power), false);

    // NC, timing and preparation evidence agree despite different machines.
    assert_eq!(a_nc, b_nc);
    assert_eq!((&a.program, a.seconds), (&b.program, b.seconds));
    assert_eq!(
        (&a.operation, &a.predecessors),
        (&b.operation, &b.predecessors)
    );
    let (x, y) = (&a.history, &b.history);
    assert_eq!(
        (&x.material, &x.cuts, &x.nc, x.end),
        (&y.material, &y.cuts, &y.nc, y.end)
    );
    assert_eq!((x.prep_s, x.finish_s), (y.prep_s, y.finish_s));
    assert_eq!(a_machine.name, b_machine.name);
    assert_ne!(json!(a_machine), json!(b_machine));

    let (fresh, fresh_nc, _) = replay(&doc, engine(power), false);
    assert_eq!(a_nc, fresh_nc);
    assert!(a.comparable(&a));
    assert!(a.comparable(&fresh));
    assert!(!a.comparable(&b));

    // Ranked proposals are audited in order. Distinct replay stocks stand in
    // for fresh rebuilds; an unmeasured or failed rebuild moves to the next.
    let s = a.seconds;
    let allow = Permissions {
        reverse_passes: true,
        recut_rims: true,
    };
    let original = a.variant("original", s + 2., Assessment::Passed);
    let trials = [
        (
            "next",
            fresh.variant("next", s + 1., Assessment::Unmeasured),
        ),
        ("quick", a.variant("quick", s, Assessment::Unmeasured)),
        ("middle", a.variant("middle", s + 0.5, Assessment::Passed)),
    ];
    let mut ranked = original.rank(trials, allow).into_iter();
    let mut audit = |tag, rebuild: &PreparedFinish| {
        let (next, proposal) = ranked.next().unwrap();
        assert_eq!(next, tag);
        proposal.confirms(rebuild)
    };
    assert!(!audit(
        "quick",
        &fresh.variant("quick", s, Assessment::Unmeasured)
    ));
    assert!(!audit(
        "middle",
        &fresh.variant("middle", s + 0.5, Assessment::Failed)
    ));
    assert!(audit(
        "next",
        &a.variant("next", s + 1., Assessment::Passed)
    ));
}
