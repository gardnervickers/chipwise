//! Bracket geometry regression. Replay canonical cutter/stock history rather
//! than inferring a cut from a motion's name, color or commanded feed.
use chipwise_cam::{Job, Planned, Planner, analyse_step, engagement_path};
use chipwise_engagement::{EngagementModel, Point, Settings, Status};

struct Leg {
    direction: [f64; 2],
    length: f64,
    first: usize,
    last: usize,
    run: usize,
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn swept_area_at_turn(model: &EngagementModel, index: usize, before: bool, diameter: f64) -> f64 {
    let m = &model.stock().moves()[index];
    let length = (m.to[0] - m.from[0]).hypot(m.to[1] - m.from[1]);
    // Look just inside the two physical legs. A point exactly at the vertex
    // has two possible tangents. Stay inside even on a very short chord.
    let offset = (diameter / 48. / length).min(0.5);
    let fraction = if before { 1. - offset } else { offset };
    let engagement = model.sample(index, fraction).unwrap();
    assert_eq!(engagement.status, Status::Ok);
    engagement.swept_area_mm2.unwrap()
}

/// Collect independent turns for which adjacent legs remove measurable
/// material. A raster cycle has three reversals across seven connected legs.
/// At least two reversals must turn under load. A bend out in air is free.
fn loaded_raster_witnesses(plan: &Planned, operation: &str) -> Vec<Point> {
    let path = engagement_path::path(plan, operation).unwrap();
    let diameter = 2. * path.cutter.tool.radius;
    let model = EngagementModel::with_geometries(
        vec![path.stock],
        path.moves,
        Settings::default(),
        path.geometries,
    )
    .unwrap();
    let mut legs: Vec<Leg> = Vec::new();
    let mut run = 0;
    let mut previous = None;
    for chord in &path.selected {
        let m = &model.stock().moves()[chord.index];
        if previous
            .is_some_and(|p: Point| p.into_iter().zip(m.from).any(|(a, b)| (a - b).abs() > 1e-7))
        {
            run += 1;
        }
        previous = Some(m.to);
        let dx = m.to[0] - m.from[0];
        let dy = m.to[1] - m.from[1];
        let length = dx.hypot(dy);
        if m.rapid || (m.to[2] - m.from[2]).abs() > 1e-7 || length < 1e-8 {
            run += 1;
            continue;
        }
        let direction = [dx / length, dy / length];
        // Coalesce a straight leg even if it was split across posted blocks
        // or native motion IDs. Curved routes keep their changing tangents.
        if let Some(prior) = legs.last_mut()
            && prior.run == run
            && dot(prior.direction, direction) > 0.99999
        {
            prior.length += length;
            prior.last = chord.index;
        } else {
            legs.push(Leg {
                direction,
                length,
                first: chord.index,
                last: chord.index,
                run,
            });
        }
    }
    let (perpendicular, parallel) = 10_f64.to_radians().sin_cos();
    let mut witnesses = Vec::new();
    for tooth in legs.windows(7) {
        if tooth[0].run != tooth[6].run || tooth.iter().any(|leg| leg.length < diameter / 10.) {
            continue;
        }
        // Alternating traverses and same-direction cross steps. Requiring
        // comparable cross-step lengths excludes an arbitrary rectilinear contour.
        let cross_steps = [tooth[1].length, tooth[3].length, tooth[5].length];
        let min_cross = cross_steps.into_iter().fold(f64::INFINITY, f64::min);
        let max_cross = cross_steps.into_iter().fold(0., f64::max);
        if min_cross < 0.75 * max_cross
            || tooth
                .windows(2)
                .any(|w| dot(w[0].direction, w[1].direction).abs() > perpendicular)
            || [0, 2, 4]
                .into_iter()
                .any(|i| dot(tooth[i].direction, tooth[i + 2].direction) > -parallel)
            || [1, 3]
                .into_iter()
                .any(|i| dot(tooth[i].direction, tooth[i + 2].direction) < parallel)
        {
            continue;
        }
        let mut loaded_reversals = 0;
        for reversal in [0, 2, 4] {
            let corner = (reversal..reversal + 2).find(|&i| {
                swept_area_at_turn(&model, tooth[i].last, true, diameter) > 0.01
                    && swept_area_at_turn(&model, tooth[i + 1].first, false, diameter) > 0.01
            });
            if let Some(i) = corner {
                loaded_reversals += 1;
                if loaded_reversals == 2 {
                    witnesses.push(model.stock().moves()[tooth[i].last].to);
                    break;
                }
            }
        }
    }
    witnesses
}

#[test]
fn automatic_bracket_roughing_avoids_repeated_loaded_raster_reversals() {
    let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
    let mut planner = Planner::default();
    let automatic = planner.plan_preview(&part, Job::default()).unwrap();
    let index = automatic
        .job
        .operations
        .iter()
        .position(|op| op.kind == "roughing")
        .unwrap();
    let id = &automatic.job.operations[index].id;
    assert_eq!(
        automatic.job.operations[index].status.as_deref(),
        Some("generated")
    );
    let mut manual = automatic.job.clone();
    manual.operations[index]
        .overrides
        .insert("strategy".into(), "raster".into());
    let raster = planner.plan_preview(&part, manual).unwrap();
    assert_eq!(
        raster.job.operations[index].status.as_deref(),
        Some("generated")
    );
    let control = loaded_raster_witnesses(&raster, id);
    assert!(
        !control.is_empty(),
        "the explicit Raster control must expose its loaded reversals"
    );
    let turns = loaded_raster_witnesses(&automatic, id);
    assert!(
        turns.is_empty(),
        "Automatic bracket has {} overlapping loaded raster windows, first at {:?}. The Raster control has {}.",
        turns.len(),
        turns.first(),
        control.len()
    );
}
