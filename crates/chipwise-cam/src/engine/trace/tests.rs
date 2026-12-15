use chipwise_toolpath::{MoveKind, Span};
use serde_json::json;

use crate::engine::spec::targets::TRACE;
use crate::intent::{Target, TraceDepth, TraceIntent};
use crate::{Job, OperationTargets, Planner as AppPlanner, analyse_step, engine::NextRegistry};

fn trace_target<'a>(plan: &'a crate::Planned, id: &str) -> &'a TraceIntent {
    let intent = plan
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap()
        .intent()
        .unwrap();
    let Target::Trace(target) = &intent.target else {
        panic!("expected trace")
    };
    target
}

const SAMPLE: &[u8] = include_bytes!("../../../../../cam/fixtures/step-units/cube-mm.step");

/// Two edges of the cube's top face that meet at a corner, in pick order.
fn top_corner_edges(part: &crate::Part) -> Vec<String> {
    let top = part.bbox.max[2];
    let edges = part.mesh["edges"].as_array().unwrap();
    let on_top: Vec<(usize, [f64; 3], [f64; 3])> = edges
        .iter()
        .enumerate()
        .filter_map(|(id, edge)| {
            let points: Vec<f64> = edge
                .as_array()?
                .iter()
                .map(|n| n.as_f64().unwrap())
                .collect();
            let flat = points.chunks_exact(3).all(|p| (p[2] - top).abs() < 1e-6);
            let first = [points[0], points[1], points[2]];
            let n = points.len();
            let last = [points[n - 3], points[n - 2], points[n - 1]];
            flat.then_some((id, first, last))
        })
        .collect();
    let (a, a_first, a_last) = on_top[0];
    let touches = |p: [f64; 3]| {
        [a_first, a_last]
            .iter()
            .any(|q| (0..3).all(|i| (p[i] - q[i]).abs() < 1e-6))
    };
    let (b, ..) = on_top[1..]
        .iter()
        .find(|(_, first, last)| touches(*first) || touches(*last))
        .expect("two top edges meet at a corner");
    vec![a.to_string(), b.to_string()]
}

/// Plans a trace along the cube's top corner and returns its cut moves'
/// levels and lengths.
fn trace(overrides: &[(&str, serde_json::Value)]) -> (Vec<f64>, f64) {
    trace_edges(top_corner_edges, overrides)
}

/// Every edge of the cube's top face, in an order that closes the loop.
fn top_loop_edges(part: &crate::Part) -> Vec<String> {
    let top = part.bbox.max[2];
    let edges = part.mesh["edges"].as_array().unwrap();
    let ends = |id: usize| {
        let points: Vec<f64> = edges[id]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_f64().unwrap())
            .collect();
        let n = points.len();
        let flat = points.chunks_exact(3).all(|p| (p[2] - top).abs() < 1e-6);
        flat.then(|| ([points[0], points[1]], [points[n - 3], points[n - 2]]))
    };
    let mut left: Vec<usize> = (0..edges.len()).filter(|&id| ends(id).is_some()).collect();
    let mut order = vec![left.remove(0)];
    let same = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6;
    let (_, mut at) = ends(order[0]).unwrap();
    while !left.is_empty() {
        let next = left
            .iter()
            .position(|&id| {
                let (a, b) = ends(id).unwrap();
                same(a, at) || same(b, at)
            })
            .expect("the top face is one loop");
        let id = left.remove(next);
        let (a, b) = ends(id).unwrap();
        at = if same(a, at) { b } else { a };
        order.push(id);
    }
    order.iter().map(ToString::to_string).collect()
}

fn trace_edges(
    pick: fn(&crate::Part) -> Vec<String>,
    overrides: &[(&str, serde_json::Value)],
) -> (Vec<f64>, f64) {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = AppPlanner::default();
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    let setup = job.setups[0].id.clone();
    let targets = OperationTargets {
        edges: pick(&part),
        ..Default::default()
    };
    let id = job
        .add_operation(TRACE.as_str(), &setup, targets, None, Default::default())
        .unwrap();
    let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    for (key, value) in overrides {
        op.overrides.insert((*key).into(), value.clone());
    }
    let planned = planner.plan_preview(&part, job).unwrap();
    let path = NextRegistry::production()
        .plan_operation(&planned, &id)
        .unwrap_or_else(|error| panic!("{overrides:?}: {error}"));
    let cuts: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|motion| motion.kind == MoveKind::Cut)
        .filter(|motion| (motion.curve.start().z - motion.curve.end().z).abs() < 1e-9)
        .collect();
    let mut levels: Vec<f64> = cuts.iter().map(|motion| motion.curve.end().z).collect();
    levels.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    // Every level runs the whole stroke: nothing was trimmed as a gouge.
    let length = |level: f64| -> f64 {
        cuts.iter()
            .filter(|motion| (motion.curve.end().z - level).abs() < 1e-6)
            .map(|motion| motion.curve.start().distance(motion.curve.end()))
            .sum()
    };
    let stroke = length(levels[0]);
    let target = trace_target(&planned, &id);
    let [guide] = target.strokes.as_slice() else {
        panic!("expected a single stroke")
    };
    let expected: std::collections::BTreeSet<_> =
        pick(&part).iter().map(|id| format!("edge-{id}")).collect();
    let resolved: std::collections::BTreeSet<_> = guide.edges.iter().cloned().collect();
    assert_eq!(resolved, expected);
    assert!((guide.guide.length() - stroke).abs() < 1e-6);
    let last = cuts.last().unwrap().curve.end();
    let z = target
        .frame
        .frame
        .inverse()
        .apply_point(chipwise_geom::PointIn::new(last))
        .into_inner()
        .z;
    assert!((z - guide.cut_z).abs() < 1e-6);
    let stock_top = overrides
        .iter()
        .any(|(key, value)| *key == "depth_from" && *value == "stock_top");
    let depth = overrides
        .iter()
        .find(|(key, _)| *key == "trace_depth_mm")
        .unwrap()
        .1
        .as_f64()
        .unwrap();
    match guide.depth {
        TraceDepth::StockTop {
            stock_top_z,
            depth_mm,
        } if stock_top => {
            assert_eq!(depth_mm, depth);
            assert_eq!(stock_top_z, guide.start_z);
            assert_eq!(guide.cut_z, stock_top_z - depth);
        }
        TraceDepth::Edge { edge_z, depth_mm } if !stock_top => {
            assert_eq!(depth_mm, depth);
            assert_eq!(guide.cut_z, edge_z - depth);
        }
        _ => panic!("wrong reference {:?}", guide.depth),
    }
    for &level in &levels {
        assert!(
            (length(level) - stroke).abs() < 1e-6,
            "{overrides:?}: level {level}"
        );
    }
    (levels, stroke)
}

#[test]
fn picked_edges_trace_at_a_depth_below_their_reference() {
    let part = analyse_step(SAMPLE).unwrap();
    let top = part.bbox.max[2];
    // From the picked edge: the tip runs the edge itself, then deeper.
    let (on_edge, length) = trace(&[("trace_depth_mm", json!(0.0))]);
    assert!(
        (on_edge.last().unwrap() - top).abs() < 1e-6,
        "{on_edge:?} vs top {top}"
    );
    // Both picked edges are one continuous stroke.
    assert!(length > 0.0);
    let (deeper, _) = trace(&[("trace_depth_mm", json!(0.3)), ("stepdown_mm", json!(1.0))]);
    assert!(
        (deeper.last().unwrap() - (top - 0.3)).abs() < 1e-6,
        "{deeper:?} {on_edge:?} top {top}"
    );
    assert_eq!(
        deeper.len(),
        on_edge.len() + usize::from(deeper.len() > on_edge.len())
    );
    // From the stock top the same depth lands lower: the cube's stock
    // stands above the part.
    let (stock, _) = trace(&[
        ("depth_from", json!("stock_top")),
        ("trace_depth_mm", json!(0.3)),
        ("stepdown_mm", json!(1.0)),
    ]);
    assert!(
        *stock.last().unwrap() > top - 0.3 + 1e-3,
        "{stock:?} vs edge depth {deeper:?}"
    );
}

#[test]
fn a_negative_trace_depth_is_refused() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = AppPlanner::default();
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    let setup = job.setups[0].id.clone();
    let targets = OperationTargets {
        edges: top_corner_edges(&part),
        ..Default::default()
    };
    let id = job
        .add_operation(TRACE.as_str(), &setup, targets, None, Default::default())
        .unwrap();
    let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    op.overrides.insert("trace_depth_mm".into(), json!(-1.0));
    let planned = planner.plan_preview(&part, job).unwrap();
    let error = NextRegistry::production()
        .plan_operation(&planned, &id)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Depth: Enter zero or a positive number"),
        "{error}"
    );
}

#[test]
fn a_closed_loop_of_picked_edges_traces_all_the_way_round() {
    let part = analyse_step(SAMPLE).unwrap();
    let side = part.bbox.max[0] - part.bbox.min[0];
    let (levels, length) = trace_edges(top_loop_edges, &[("trace_depth_mm", json!(0.3))]);
    assert!((levels.last().unwrap() - (part.bbox.max[2] - 0.3)).abs() < 1e-6);
    assert!((length - 4.0 * side).abs() < 1e-6, "{length}");
}

#[test]
fn guide_chains_trace_opposite_cube_edges_without_cutting_across() {
    let part = analyse_step(SAMPLE).unwrap();
    let edges = top_loop_edges(&part);
    let picks = [0, 2].map(|i| {
        part.geometry_chain(&[format!("edge-{}", edges[i])], i == 2)
            .unwrap()
    });
    let expected = picks.each_ref().map(|c| part.resolve_chain(c).unwrap());
    let mut planner = AppPlanner::default();
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    let setup = job.setups[0].id.clone();
    let id = job
        .add_operation(
            TRACE.as_str(),
            &setup,
            OperationTargets {
                chains: picks.to_vec(),
                ..Default::default()
            },
            None,
            Default::default(),
        )
        .unwrap();
    let planned = planner.plan_preview(&part, job).unwrap();
    let path = NextRegistry::production()
        .plan_operation(&planned, &id)
        .unwrap();
    let cuts: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|m| {
            m.kind == MoveKind::Cut
                && m.curve
                    .start()
                    .truncate()
                    .distance(m.curve.end().truncate())
                    > 1e-5
        })
        .collect();
    assert!(!cuts.is_empty());
    let target = trace_target(&planned, &id);
    assert!(target.separate_chains);
    assert_eq!(target.sources.guides.resolved_chains, picks);
    assert_eq!(target.strokes.len(), picks.len());
    for (index, stroke) in target.strokes.iter().enumerate() {
        assert_eq!(stroke.edges, picks[index].edges);
        let guide = stroke.guide.points();
        for (xy, xyz) in [
            (guide[0], expected[index][0]),
            (*guide.last().unwrap(), *expected[index].last().unwrap()),
        ] {
            let point = target
                .frame
                .frame
                .inverse()
                .apply_point(chipwise_geom::PointIn::new(
                    chipwise_geom::Point3::from_array(xyz),
                ))
                .into_inner();
            assert!(point.truncate().distance(xy) < 1e-8);
        }
    }
    let mut seen = [false; 2];
    for motion in cuts {
        let (a, b) = (
            motion.curve.start().truncate(),
            motion.curve.end().truncate(),
        );
        let i = expected
            .iter()
            .position(|points| {
                let p = chipwise_geom::Point2::new(points[0][0], points[0][1]);
                let q = points.last().unwrap();
                let seg = chipwise_geom::plane2d::Seg2::Line {
                    from: p,
                    to: chipwise_geom::Point2::new(q[0], q[1]),
                };
                seg.closest_point(a).distance(a) < 0.001
                    && seg.closest_point(b).distance(b) < 0.001
                    && (b - a).dot(seg.to() - p) > 0.
            })
            .expect("each cut must stay on one directed picked edge");
        seen[i] = true;
    }
    assert_eq!(seen, [true, true]);
}

/// Picked edges enter each level along their stroke at the ramp angle
/// instead of plunging (#79). A steeper angle ramps over a shorter run.
#[test]
fn picked_edges_ramp_into_each_level_along_the_stroke() {
    let part = analyse_step(SAMPLE).unwrap();
    let ramps = |angle: f64| {
        let mut planner = AppPlanner::default();
        let mut job = planner
            .plan_preview_with_registry(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, Job::default())
                    .unwrap(),
                &NextRegistry::default(),
            )
            .unwrap()
            .job;
        let setup = job.setups[0].id.clone();
        let targets = OperationTargets {
            edges: top_corner_edges(&part),
            ..Default::default()
        };
        let id = job
            .add_operation(TRACE.as_str(), &setup, targets, None, Default::default())
            .unwrap();
        let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
        for (key, value) in [
            ("depth_from", json!("stock_top")),
            ("trace_depth_mm", json!(1.0)),
            ("stepdown_mm", json!(0.5)),
            ("ramp_angle_deg", json!(angle)),
        ] {
            op.overrides.insert(key.into(), value);
        }
        let planned = planner.plan_preview(&part, job).unwrap();
        let path = NextRegistry::production()
            .plan_operation(&planned, &id)
            .unwrap_or_else(|error| panic!("{angle}°: {error}"));
        path.spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|motion| motion.kind == MoveKind::Ramp)
            .map(|motion| (motion.curve.start(), motion.curve.end()))
            .collect::<Vec<_>>()
    };
    let run = |ramps: &[(chipwise_geom::Point3, chipwise_geom::Point3)], angle: f64| {
        let slope = chipwise_trig::tan(angle.to_radians());
        let mut run = 0.0;
        for (from, to) in ramps {
            let across = from.truncate().distance(to.truncate());
            assert!(
                across > 0.0 || (from.z - to.z).abs() < 1e-9,
                "{angle}°: a plunge {from} {to}"
            );
            assert!(
                from.z - to.z <= slope * across + 1e-6,
                "{angle}°: too steep {from} {to}"
            );
            run += across;
        }
        run
    };
    let (gentle, steep) = (ramps(2.0), ramps(10.0));
    assert!(!gentle.is_empty() && !steep.is_empty());
    assert!(run(&gentle, 2.0) > run(&steep, 10.0));
}

// A lead set on a trace is the entry: the stroke no longer ramps in, and a
// lead that cannot start in air refuses the toolpath instead of being left out.
#[test]
fn a_trace_lead_that_cannot_start_in_air_refuses_the_toolpath() {
    let part = analyse_step(SAMPLE).unwrap();
    let plan = |overrides: &[(&str, serde_json::Value)]| {
        let mut planner = AppPlanner::default();
        let mut job = planner
            .plan_preview_with_registry(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, Job::default())
                    .unwrap(),
                &NextRegistry::default(),
            )
            .unwrap()
            .job;
        let setup = job.setups[0].id.clone();
        let targets = OperationTargets {
            edges: top_corner_edges(&part),
            ..Default::default()
        };
        let id = job
            .add_operation(TRACE.as_str(), &setup, targets, None, Default::default())
            .unwrap();
        let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
        for (key, value) in overrides {
            op.overrides.insert((*key).into(), value.clone());
        }
        let planned = planner.plan_preview(&part, job).unwrap();
        NextRegistry::production()
            .plan_operation(&planned, &id)
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    // The cube's blank stands around the picked edges, so no lead at depth
    // starts in air.
    let error = plan(&[("lead_in_line_mm", json!(2.0))]).unwrap_err();
    assert!(error.contains("No admissible entry, lead-in"), "{error}");
    let error = plan(&[
        ("lead_in_line_mm", json!(2.0)),
        ("lead_out_different", json!(true)),
    ])
    .unwrap_err();
    assert!(
        error.contains("A trace leads in and out together"),
        "{error}"
    );
}
