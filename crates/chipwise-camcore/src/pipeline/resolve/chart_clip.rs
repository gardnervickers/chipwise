//! Preserve chart-space decisions through a custom chart's certified lift.

use super::*;
use crate::pattern::ChartPath;
use chipwise_geom::plane2d::Seg2;

/// A nonstandard chart has no analytic inverse-travel bound. A sampled
/// inverse of the lifted guide can both miss exclusions and shorten runs.
/// Clip the directed source before lifting, then retain all ordinary motion,
/// obstacle and selection checks on the resulting chords.
pub(super) fn partition(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    selection: Option<&SelectionRegion>,
    pass: &mut Pass,
    trimmed: &mut SelectionTrim,
) -> Result<Vec<bool>, PlanError> {
    let Some(region) = selection.filter(|r| job.chart.standard().is_none() && r.is_active(true))
    else {
        return Ok(Vec::new());
    };
    let invalid = |message: &str| {
        PlanError::new(
            &job.op,
            Stage::Chart,
            None,
            PlanErrorKind::InvalidInput,
            message,
        )
    };
    let Pass::Chart {
        info,
        path,
        projection,
    } = pass
    else {
        return Err(invalid(
            "Selection on a custom chart requires a directed chart path with a certified lift.",
        ));
    };
    path.validate(info.depth, &job.op, &env.cancellation)?;
    if !matches!(
        projection.as_ref().unwrap_or(&job.projection),
        Projection::CheckOnly | Projection::CheckOnlyAnalytic
    ) || job.chart.period().is_some_and(|p| p != Point2::ZERO)
        || !region.on.is_empty()
        || path
            .depths
            .as_ref()
            .is_some_and(|depths| depths.iter().any(|&depth| depth != info.depth))
        || !info.kind.is_cutting()
        || path
            .segments
            .iter()
            .any(|s| !matches!(s, Seg2::Line { .. }))
    {
        return Err(invalid(
            "For a custom chart area supply directed level lines in one nonperiodic chart with check-only projection.",
        ));
    }

    let mut partition = ChartPath::new(Vec::new());
    let mut excluded = Vec::new();
    for (i, &line) in path.segments.iter().enumerate() {
        env.cancellation.check(&job.op, Stage::Chart)?;
        let mut add = |start, end, outside| {
            if start < end {
                partition.segments.push(Seg2::Line {
                    from: line.point_at(start),
                    to: line.point_at(end),
                });
                if let Some(intent) = &path.intent {
                    partition
                        .intent
                        .get_or_insert_with(Vec::new)
                        .push(intent[i]);
                }
                excluded.push(outside);
            }
        };
        let intervals = region
            .line_intervals(line)
            .map_err(|error| invalid(&error.to_string()))?;
        let mut end = 0.0;
        for interval in intervals {
            add(end, interval.start, true);
            add(interval.start, interval.end, false);
            end = interval.end;
        }
        add(end, 1.0, true);
    }
    if !excluded.contains(&true) {
        return Ok(Vec::new());
    }
    if info.prepared_entry || info.wear.is_some() {
        return Err(invalid(
            "A chart trim would invalidate the prepared entry or wear leads.",
        ));
    }
    info.loop_seam = None;
    info.entry_runway = None;
    info.finish_link = None;
    trimmed.boundary += excluded.iter().filter(|&&x| x).count();
    *path = partition;
    Ok(excluded)
}
