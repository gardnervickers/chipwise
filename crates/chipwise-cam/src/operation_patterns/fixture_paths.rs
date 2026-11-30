//! Keep explicit trace entries and exits clear of the scoped fixture limits.
use camlib::{
    Point,
    limits::{Limits, REGION_CLEARANCE},
    motion::{Curve, Plane, PreparedCurve},
    planar::{ConstructionOptions, PreparedRegion},
    trace::{TracePath, TraceSegment},
};
use serde_json::Value;

use super::{MAX_EDGE_TESTS, MAX_PATHS, number};

pub(crate) fn clip_fixture_paths(
    paths: Vec<TracePath>,
    built: &Value,
    depth: f64,
    radius: f64,
) -> Result<(Vec<TracePath>, bool), String> {
    let (paths, clipped) = clip_fixture_paths_with_indices(paths, built, depth, radius)?;
    Ok((paths, !clipped.is_empty()))
}

pub(crate) fn clip_fixture_paths_with_indices(
    paths: Vec<TracePath>,
    built: &Value,
    depth: f64,
    radius: f64,
) -> Result<(Vec<TracePath>, Vec<usize>), String> {
    let Some(raw) = built.get("limits").filter(|value| !value.is_null()) else {
        return Ok((paths, Vec::new()));
    };
    let limits: Limits = serde_json::from_value(raw.clone())
        .map_err(|error| format!("invalid trace limits: {error}"))?;
    if !limits.avoid.iter().any(|area| area.top_z_mm > depth) {
        return Ok((paths, Vec::new()));
    }
    let options = ConstructionOptions {
        tolerance_mm: number(built, "tolerance_mm")?,
    };
    let areas = limits
        .avoid
        .iter()
        .filter(|area| area.top_z_mm > depth)
        .map(|area| area.region.prepare(options))
        .collect::<Result<Vec<_>, _>>()?;

    // The same native limits remain attached to the operation. Give their
    // independent path proof room to check every newly placed entry and exit.
    let clearance = radius + options.tolerance_mm.max(REGION_CLEARANCE) + options.tolerance_mm;
    let mut work = 0;
    let mut restricted = Vec::new();
    let mut clipped = Vec::new();
    for (index, path) in paths.into_iter().enumerate() {
        let mut current: Option<TracePath> = None;
        let mut at = path.start_mm;
        for segment in path.segments {
            let curve = trace_curve(at, &segment, depth);
            let end = xy(curve.end());
            let curve = curve.prepare(options.tolerance_mm)?;
            let spans = allowed_spans(&curve, &areas, clearance, &mut work)?;
            if spans.as_slice() != [[0., 1.]] && restricted.last() != Some(&index) {
                restricted.push(index);
            }
            let mut reaches_end = false;
            for [start, finish] in spans {
                if curve.length_mm() * (finish - start) <= 16. * options.tolerance_mm {
                    continue;
                }
                if start > 0. {
                    clipped.extend(current.take());
                }
                let origin = xy(curve.position(start)?);
                let path = current.get_or_insert_with(|| TracePath {
                    start_mm: origin,
                    segments: Vec::new(),
                });
                let section = match segment {
                    TraceSegment::Line { .. } => TraceSegment::Line {
                        end_mm: xy(curve.position(finish)?),
                    },
                    TraceSegment::Arc {
                        center_mm,
                        sweep_rad,
                    } => TraceSegment::Arc {
                        center_mm,
                        sweep_rad: sweep_rad * (finish - start),
                    },
                };
                path.segments.push(section);
                reaches_end = finish == 1.;
            }
            // Even an entirely blocked segment must separate safe paths on
            // either side of it.
            if !reaches_end {
                clipped.extend(current.take());
            }
            if clipped.len() > MAX_PATHS {
                return Err("fixture limits leave too many separate finish paths".into());
            }
            at = end;
        }
        clipped.extend(current);
    }
    if clipped.is_empty() {
        return Err("fixture clearance covers all selected finish paths".into());
    }
    Ok((clipped, restricted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(x: f64) -> Value {
        json!({
            "tolerance_mm": 0.00001,
            "limits":{"avoid":[{
                "top_z_mm":2.,
                "region":{
                    "version":1,"units":"mm","name":"clamp","boundary_error_mm":0.,
                    "components":[{"outer":{"vertices":[[x-1.,-1.,0.],[x+1.,-1.,0.],[x+1.,1.,0.],[x-1.,1.,0.]]}}]
                }
            }]}
        })
    }

    #[test]
    fn a_protected_stretch_keeps_both_sides_of_an_ordered_pass() {
        let paths = vec![TracePath {
            start_mm: [-4., 0.],
            segments: vec![TraceSegment::Line { end_mm: [4., 0.] }],
        }];
        let (clipped, restricted) = clip_fixture_paths(paths, &fixture(0.), -1., 0.5).unwrap();
        assert!(restricted);
        assert_eq!(clipped.len(), 2);
        assert_eq!(clipped[0].start_mm, [-4., 0.]);
        assert!(
            matches!(clipped[0].segments.as_slice(), [TraceSegment::Line { end_mm }]
            if (-1.56..=-1.52).contains(&end_mm[0]) && end_mm[1] == 0.)
        );
        assert!((1.52..=1.56).contains(&clipped[1].start_mm[0]));
        assert!(
            matches!(clipped[1].segments.as_slice(), [TraceSegment::Line { end_mm }]
            if *end_mm == [4., 0.])
        );
    }

    #[test]
    fn an_arc_with_an_obstructed_entry_keeps_its_clear_sweep() {
        let paths = vec![TracePath {
            start_mm: [4., 0.],
            segments: vec![TraceSegment::Arc {
                center_mm: [0., 0.],
                sweep_rad: std::f64::consts::TAU,
            }],
        }];
        let (clipped, restricted) = clip_fixture_paths(paths, &fixture(4.), -1., 0.5).unwrap();
        assert!(restricted);
        assert_eq!(clipped.len(), 1);
        assert!(clipped[0].start_mm[1] > 1.5);
        assert!(
            matches!(clipped[0].segments.as_slice(), [TraceSegment::Arc { center_mm, sweep_rad }]
            if *center_mm == [0., 0.] && (5.3..5.6).contains(sweep_rad))
        );
    }
}

fn allowed_spans(
    curve: &PreparedCurve,
    areas: &[PreparedRegion],
    clearance: f64,
    work: &mut usize,
) -> Result<Vec<[f64; 2]>, String> {
    let mut allowed: Vec<[f64; 2]> = Vec::new();
    let mut pending = vec![[0., 1.]];
    while let Some([start, end]) = pending.pop() {
        *work += areas.len();
        if *work > MAX_EDGE_TESTS {
            return Err("finish path fixture proof exceeds the checked work limit".into());
        }
        let mid = (start + end) / 2.;
        let point = xy(curve.position(mid)?);
        let mut margin = f64::INFINITY;
        for area in areas {
            let query = area.query(point)?;
            if let Some(signed) = query.signed_clearance_mm {
                margin = margin.min(-signed - query.uncertainty_mm - clearance);
            }
        }
        // Boundary distance is 1-Lipschitz. The path length to the midpoint
        // bounds the displacement of every other point in this interval.
        let half_span = curve.length_mm() * (end - start) / 2.;
        if margin >= half_span {
            if let Some(last) = allowed.last_mut().filter(|last| last[1] == start) {
                last[1] = end;
            } else {
                allowed.push([start, end]);
            }
        } else if half_span > 0.005 && margin > -half_span {
            pending.push([mid, end]);
            pending.push([start, mid]);
        }
    }
    Ok(allowed)
}

fn xy([x, y, _]: [f64; 3]) -> Point {
    [x, y]
}

pub(super) fn trace_curve([x, y]: Point, segment: &TraceSegment, depth: f64) -> Curve {
    let start = [x, y, depth];
    match *segment {
        TraceSegment::Line { end_mm: [u, v] } => Curve::Line {
            start,
            end: [u, v, depth],
        },
        TraceSegment::Arc {
            center_mm: [cx, cy],
            sweep_rad,
        } => {
            let radius = (x - cx).hypot(y - cy);
            let (sin, cos) = ((y - cy).atan2(x - cx) + sweep_rad).sin_cos();
            Curve::Arc {
                start,
                end: [cx + radius * cos, cy + radius * sin, depth],
                center: [cx, cy, depth],
                plane: Plane::Xy,
                sweep_rad,
            }
        }
    }
}
