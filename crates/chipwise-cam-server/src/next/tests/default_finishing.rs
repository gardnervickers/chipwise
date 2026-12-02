use std::collections::BTreeSet;

use chipwise_cam::{Planner, analyse_step, engine::NextRegistry};
use chipwise_sim::stock::RegionKind;

use super::{BRACKET, bottom_roughing::posted_evidence};
use crate::draft::Draft;

#[test]
fn default_finishing_after_roughing() {
    const SPACING_MM: f64 = 0.25;
    let mut failures = Vec::new();
    for (filename, step, min_floors, min_walls) in [
        ("bracket.step", BRACKET, 4, 2),
        (
            "manifold.step",
            include_bytes!("../../../../../cam/samples/manifold.step").as_slice(),
            6,
            6,
        ),
        (
            "mold.step",
            include_bytes!("../../../../../cam/samples/mold.step").as_slice(),
            4,
            0,
        ),
        // The same STEP generated for persona round goal-r2 with seed 20261201.
        (
            "challenge-16653068502039449290.step",
            include_bytes!("../../../../../cam/fixtures/challenge-16653068502039449290.step")
                .as_slice(),
            3,
            2,
        ),
    ] {
        let part = analyse_step(step).unwrap();
        let job = Draft::new(filename, &part.sha256).prepare(&part).unwrap();
        let mut planner = Planner::default();
        let outline = planner
            .outline(&part, job.clone(), NextRegistry::production())
            .unwrap();
        let finishes =
            outline.job.operations.iter().filter(|op| {
                op.enabled && matches!(op.kind.as_str(), "flat_finish" | "wall_finish")
            });
        // The outline preserves intent before any incoming-stock refusal can
        // switch a finish off. Require the previously recognized finish counts.
        let (floors, walls) = finishes
            .clone()
            .partition::<Vec<_>, _>(|op| op.kind == "flat_finish");
        assert!(floors.len() >= min_floors, "{filename}: floors {floors:?}");
        assert!(walls.len() >= min_walls, "{filename}: walls {walls:?}");
        eprintln!(
            "{filename}: checking {} floor finishes and {} wall finishes",
            floors.len(),
            walls.len()
        );

        let planned = planner.plan_with_final_stock(&part, job).unwrap();
        let failure_count = failures.len();
        for finish in finishes {
            let outcome = planned
                .operation_outcomes
                .iter()
                .find(|outcome| outcome["id"] == finish.id)
                .unwrap_or_else(|| panic!("{filename}: missing {}", finish.name));
            if outcome["status"] != "planned" || !outcome["reason"].is_null() {
                failures.push(format!("{filename}: {outcome:?}"));
                continue;
            }
            let program = planned
                .programs
                .iter()
                .find(|program| program.setup == finish.setup)
                .unwrap();
            let finish_index = program
                .toolpaths
                .iter()
                .position(|path| path.op.0 == finish.id)
                .unwrap_or_else(|| panic!("{filename}: {} has no path", finish.name));
            let setup = crate::geometry::display_setup(&outline, Some(&finish.setup)).unwrap();
            let rougher = setup["operations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|target| target["kind"] == "roughing" && target["roughing_region"].is_null())
                .unwrap_or_else(|| panic!("{filename}: {} has no default rougher", finish.setup));
            if !program.toolpaths[..finish_index]
                .iter()
                .any(|path| rougher["id"] == path.op.0)
            {
                failures.push(format!(
                    "{filename}: {} has no preceding bulk roughing path in {}",
                    finish.name, finish.setup
                ));
            }
        }
        if failures.len() != failure_count {
            for failure in &failures[failure_count..] {
                eprintln!("{failure}");
            }
            continue;
        }
        assert!(
            planned.export.eligible,
            "{filename}: {:?}",
            planned.export.blocking_reasons
        );

        let mut previous_stock = None;
        for program in &planned.programs {
            let label = format!("{filename}, {}", program.setup);
            eprintln!("{label}: replaying posted motion");
            let (case, evidence) = posted_evidence(&part, &planned, program);
            let decoded = evidence.decode(SPACING_MM).unwrap();
            // Posted motion is decoded into part coordinates in both setups.
            // A physical flip therefore leaves the previous stock in the same frame.
            let replay = match previous_stock.take() {
                Some(stock) => decoded.simulate_from_stock(&case, stock),
                None => decoded.simulate(&case),
            }
            .unwrap_or_else(|error| panic!("{label}: {error}"));
            assert!(
                replay.fidelity_gates.iter().all(|gate| gate.pass),
                "{label}: {:?}",
                replay.fidelity_gates
            );
            let sweep = replay.sweep;
            assert!(
                sweep.machine_collision.is_none(),
                "{label}: {:?}",
                sweep.machine_collision
            );
            assert!(
                sweep.fixture_collisions.is_empty(),
                "{label}: {:?}",
                sweep.fixture_collisions.first()
            );
            assert!(
                sweep.part_collisions.is_empty(),
                "{label}: {:?}",
                sweep.part_collisions.first()
            );
            let stock = sweep.simulation;
            assert!(
                stock.collisions.is_empty(),
                "{label}: stock collision or rapid through stock: {:?}",
                stock.collisions.first()
            );
            if stock.summary.gouge_max_mm != 0.0 {
                let mut seen = BTreeSet::new();
                let regions = stock
                    .regions
                    .iter()
                    .filter(|region| region.kind == RegionKind::Gouge && seen.insert(region.op))
                    .map(|region| {
                        let operation = region
                            .op
                            .and_then(|index| program.toolpaths.get(index))
                            .map(|path| path.op.0.as_str());
                        (operation, region)
                    })
                    .collect::<Vec<_>>();
                failures.push(format!(
                    "{label}: posted gouge {:.6} mm, first region per operation {regions:?}",
                    stock.summary.gouge_max_mm
                ));
            }
            previous_stock = Some(stock);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
