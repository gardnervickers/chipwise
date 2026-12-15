//! Review cues. No cue is a clearance proof, release finding or proposed edit.
use super::*;
use crate::evidence::Point;
use chipwise_kinematics::{norm, sub};
use chipwise_sim::{motion::MoveSemantic, verdict::Simulation};
use std::{collections::BTreeMap, sync::atomic::AtomicBool};

#[derive(Serialize, Debug)]
pub struct Event {
    op: usize,
    category: &'static str,
    first: usize,
    last: usize,
    start: f64,
    end: f64,
    tip: Point,
    time: f64,
    witness: usize,
    mm: f64,
    evidence: Value,
}

fn comparable(row: &Row, ops: &[Operation]) -> bool {
    row.coverage == "sampled"
        && row.contacts > 0
        && row.mm3.is_some_and(|v| v > 0.)
        && matches!(ops[row.op.unwrap()].kind, OpKind::Roughing | OpKind::Facing)
}

// Distance weighting keeps many short NC segments from overwhelming a
// long pass. Choose the upper median for exact half-distance ties.
// Compare only within this operation and this cutting assembly.
fn references(rows: &[Row], ops: &[Operation]) -> BTreeMap<(usize, u32), f64> {
    let mut groups = BTreeMap::<_, Vec<(f64, f64)>>::new();
    for r in rows.iter().filter(|r| comparable(r, ops)) {
        let d = r.length();
        groups
            .entry((r.op.unwrap(), r.tool.unwrap()))
            .or_default()
            .push((r.mm3.unwrap() / d, d));
    }
    groups
        .into_iter()
        .filter_map(|(key, mut group)| {
            group.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut half = 0.5 * group.iter().map(|(_, d)| d).sum::<f64>();
            group.into_iter().find_map(|(area, d)| {
                half -= d;
                (half < 0.).then_some((key, area))
            })
        })
        .collect()
}

fn adjacent(a: &Row, b: &Row) -> bool {
    a.op == b.op && a.tool == b.tool && (a.t1 - b.t0).abs() < 1e-6 && norm(sub(a.to, b.from)) < 1e-6
}

pub fn events(rows: &[Row], ops: &[Operation]) -> Vec<Event> {
    let mut events = vec![];
    let reference = references(rows, ops);
    let classify = |r: &Row| {
        if r.travel() && r.op.is_some() {
            return Some("travel");
        }
        if r.coverage != "sampled" {
            return None;
        }
        if r.mm3 == Some(0.) && r.contacts == 0 && r.unresolved == 0 {
            return Some("empty");
        }
        if let Some(area) = reference.get(&(r.op?, r.tool?))
            && r.mm3? > 0.
            && r.mm3? / r.length() < 0.15 * area
        {
            return Some(if r.contacts > 0 && r.unresolved == 0 {
                "light"
            } else {
                "trace"
            });
        }
        None
    };
    let mut i = 0;
    while i < rows.len() {
        let first = i;
        let a = &rows[i];
        i += 1;
        let Some(category) = classify(a) else {
            continue;
        };
        while i < rows.len()
            && adjacent(&rows[i - 1], &rows[i])
            && classify(&rows[i]) == Some(category)
        {
            i += 1;
        }
        let span = &rows[first..i];
        let b = &rows[i - 1];
        let mm = span.iter().map(Row::length).sum::<f64>();
        if b.t1 - a.t0 < 0.5 || mm < a.diameter {
            continue;
        }
        let op = a.op.unwrap();
        let peak = span
            .iter()
            .filter_map(|r| r.peak)
            .max_by(|a, b| a.width.total_cmp(&b.width));
        let evidence = if category == "travel" {
            // Exclude tool changes and entry/exit. No assumption that the
            // chord is safe or the return is dispensable.
            if first == 0
                || i == rows.len()
                || !adjacent(&rows[first - 1], a)
                || !adjacent(b, &rows[i])
                || rows[first - 1].kind != Some(MoveSemantic::Cut)
                || rows[i].kind != Some(MoveSemantic::Cut)
            {
                continue;
            }
            let chord = norm(sub(b.to, a.from));
            json!({
                "chord_mm": chord,
                "extra_distance_mm": (mm - chord).max(0.),
                "retracts": span.iter().filter(|r| r.kind == Some(MoveSemantic::Retract)).count()
            })
        } else {
            let mm3 = span.iter().map(|r| r.mm3.unwrap()).sum::<f64>();
            json!({
                "mm3": mm3,
                "peak_mm": peak.map(|p| p.width),
                "area_mm2": mm3 / mm,
                "reference_mm2": reference.get(&(op, a.tool.unwrap())),
                "unresolved": span.iter().map(|r| r.unresolved).sum::<usize>(),
                "contacts": span.iter().map(|r| r.contacts).sum::<usize>(),
                "probes": span.iter().map(|r| r.probes).sum::<usize>()
            })
        };
        events.push(Event {
            op,
            category,
            first,
            last: i - 1,
            start: a.t0,
            end: b.t1,
            tip: peak.map_or(a.from, |p| p.tip),
            time: peak.map_or(a.t0, |p| p.time),
            witness: peak.map_or(first, |p| p.index),
            mm,
            evidence,
        });
    }
    let hits: Vec<_> = rows.iter().flat_map(|r| r.high.iter()).collect();
    for run in hits.chunk_by(|a, b| {
        (a.end - b.start).abs() < 1e-8
            && (a.index == b.index
                || (b.index == a.index + 1 && adjacent(&rows[a.index], &rows[b.index])))
    }) {
        if run.len() < 2 {
            continue;
        }
        let peak = run
            .iter()
            .max_by(|a, b| a.width.total_cmp(&b.width))
            .unwrap();
        let row = &rows[peak.index];
        let op = row.op.unwrap();
        let pct = ops[op].engagement_pct.unwrap();
        let last = run.last().unwrap();
        events.push(Event {
            op,
            category: "wide",
            first: run[0].index,
            last: last.index,
            start: run[0].start,
            end: last.end,
            witness: peak.index,
            tip: peak.tip,
            time: peak.time,
            mm: run.iter().map(|hit| hit.mm).sum(),
            evidence: json!({
                "peak_mm": peak.width, "target_mm": pct * row.diameter / 100.,
                "target_pct": pct, "samples": run.len()
            }),
        });
    }
    events.sort_by(|a, b| (b.end - b.start).total_cmp(&(a.end - a.start)));
    events
}

// Group only excess voxels whose nearest target is a resolved finish
// face. A face may be bounded, shared, intentionally left or inaccessible.
// Attribute the selection, never a failed cut or a fictitious NC line.
pub fn finish(
    stock: &Simulation,
    ops: &[Operation],
    frame: Frame,
    tolerance: f64,
) -> Result<Vec<Value>> {
    let mut regions = vec![];
    let pitch = stock.resolution_mm();
    let cell = stock.grid().pitch.into_iter().product::<f64>();
    for (op, operation) in ops.iter().enumerate() {
        if !matches!(operation.kind, OpKind::FlatFinish | OpKind::OutsideProfile)
            || operation.faces.is_empty()
        {
            continue;
        }
        let (Some(floor), Some(wall)) = (operation.floor_leave, operation.wall_leave) else {
            continue;
        };
        let leave = floor.max(wall);
        let threshold = tolerance + pitch + leave;
        let review = stock.leftover_review_where(
            |_, hit| operation.faces.contains(&(hit.face as u64)) && hit.distance > threshold,
            |_, _| false,
            &AtomicBool::new(false),
        )?;
        for r in review.regions {
            if r.volume_mm3 >= 8. * cell {
                regions.push(
                    json!({"op":op,"time":stock.end_time(),"point":frame.model(r.location),
                    "mm3":r.volume_mm3,"peak_mm":r.max_mm,"threshold_mm":threshold}),
                );
            }
        }
    }
    regions.sort_by(|a, b| {
        b["mm3"]
            .as_f64()
            .unwrap()
            .total_cmp(&a["mm3"].as_f64().unwrap())
    });
    Ok(regions)
}
