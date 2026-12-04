//! Optional witnesses for separating raster, contour and motion decisions.

use std::{cell::RefCell, error::Error, path::Path};

use serde::Serialize;

use crate::section::Point;

use super::{
    chart::Chart,
    contour::Contour,
    field::{Component, Field},
    fronts_pde::Grid,
    geometry::{add, distance, scale},
};

#[derive(Serialize)]
struct Record {
    stage: &'static str,
    kind: &'static str,
    count: usize,
    points: Vec<Point>,
    values: Vec<f64>,
}

struct Trace {
    probes: Vec<Point>,
    records: Vec<Record>,
}

thread_local! {
    static TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) };
}

pub(crate) fn write<T>(
    probes: Vec<Point>,
    output: &Path,
    plan: impl FnOnce() -> T,
) -> Result<T, Box<dyn Error>> {
    TRACE.with_borrow_mut(|slot| {
        *slot = Some(Trace {
            probes,
            records: Vec::new(),
        })
    });
    let result = plan();
    if let Some(trace) = TRACE.with_borrow_mut(Option::take) {
        crate::write_json(output, &trace.records)?;
    }
    Ok(result)
}

pub(super) fn regions(field: &Field, components: &[Component]) {
    TRACE.with_borrow_mut(|trace| {
        if let Some(trace) = trace {
            let points = components
                .iter()
                .map(|c| {
                    let sum = c
                        .cells
                        .iter()
                        .fold([0.0; 2], |sum, &cell| add(sum, field.index_point(cell)));
                    scale(sum, (c.cells.len() as f64).recip())
                })
                .collect();
            trace.records.push(Record {
                stage: "regions",
                kind: "connected stock",
                count: components.len(),
                points,
                values: components
                    .iter()
                    .map(|c| c.cells.len() as f64 * field.pitch.powi(2))
                    .collect(),
            });
            trace.records.push(Record {
                stage: "field",
                kind: "initial stock distance",
                count: 1,
                points: trace.probes.clone(),
                values: trace
                    .probes
                    .iter()
                    .map(|&p| field.sample_distance(p))
                    .collect(),
            });
        }
    });
}

pub(super) fn in_chart<T>(chart: Chart, plan: impl FnOnce() -> T) -> T {
    TRACE.with_borrow_mut(|slot| {
        if let Some(trace) = slot {
            for p in &mut trace.probes {
                *p = chart.local(*p);
            }
        }
    });
    let result = plan();
    TRACE.with_borrow_mut(|slot| {
        if let Some(trace) = slot {
            for record in &mut trace.records {
                for p in &mut record.points {
                    *p = chart.world(*p);
                }
                match record.stage {
                    "regions" => {
                        for area in &mut record.values {
                            *area *= chart.mm_per_unit.powi(2);
                        }
                    }
                    "field" if record.kind == "initial stock distance" => {
                        for value in &mut record.values {
                            *value *= chart.mm_per_unit;
                        }
                    }
                    "fronts" | "trims" => {
                        if record.stage == "trims" {
                            record.values[0] *= chart.mm_per_unit;
                        }
                        for value in record.values[1..].iter_mut().step_by(2) {
                            *value *= chart.mm_per_unit;
                        }
                    }
                    _ => {}
                }
            }
        }
    });
    result
}

pub(super) fn harmonic(grid: Option<&Grid>) {
    TRACE.with_borrow_mut(|trace| {
        if let Some(trace) = trace {
            trace.records.push(Record {
                stage: "field",
                kind: "harmonic potential",
                count: grid.map_or(0, |grid| grid.active_components),
                points: trace.probes.clone(),
                values: grid.map_or_else(Vec::new, |grid| {
                    trace.probes.iter().map(|&p| grid.sample_value(p)).collect()
                }),
            });
        }
    });
}

pub(super) fn fronts(kind: &'static str, iso: f64, contours: &[Contour]) {
    chains(
        "fronts",
        kind,
        iso,
        contours.iter().map(|c| (c.points.as_slice(), c.closed)),
    );
}

pub(super) fn trims(skipped: f64, intervals: &[Vec<Point>]) {
    chains(
        "trims",
        "loaded intervals",
        skipped,
        intervals.iter().map(|c| (c.as_slice(), false)),
    );
}

fn chains<'a>(
    stage: &'static str,
    kind: &'static str,
    scalar: f64,
    chains: impl Iterator<Item = (&'a [Point], bool)>,
) {
    TRACE.with_borrow_mut(|trace| {
        if let Some(trace) = trace {
            let mut record = Record {
                stage,
                kind,
                count: 0,
                points: Vec::new(),
                values: vec![scalar],
            };
            for (points, closed) in chains {
                let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
                    continue;
                };
                record.count += 1;
                record.points.extend([first, last]);
                record.values.push(
                    points.windows(2).map(|p| distance(p[0], p[1])).sum::<f64>()
                        + if closed { distance(last, first) } else { 0.0 },
                );
                record.values.push(f64::from(closed));
            }
            trace.records.push(record);
        }
    });
}
