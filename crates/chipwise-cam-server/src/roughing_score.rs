//! Compare sampled cutter loading on native, already-generated roughing paths.
//! All earlier cutting chords contribute to stock, including those never scored.
mod slotting;
use crate::roughing_force::ForceSource;
use camlib::motion::MoveKind;
use chipwise_cam::{
    Planned,
    engagement_path::{Chord, Path, path},
};
use chipwise_engagement::{EngagementModel, Point, Settings, Status};
use serde::Serialize;
pub(crate) use slotting::Slotting;

const TRACE_BINS: usize = 80;
const TIME_SAMPLES: usize = 960;
const PER_KIND: usize = 96;
const STOCK_GRID: usize = 40;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Score {
    pub(crate) peak_chip_area_mm2: f64,
    pub(crate) peak_angle_deg: f64,
    pub(crate) peak_move: u64,
    pub(crate) peak_point: Point,
    pub(crate) seconds: f64,
    pub(crate) samples: usize,
    /// Sample maxima in equal-duration time bins, mm² (unscaled).
    pub(crate) trace: Vec<f64>,
    pub(crate) max_sampled_mean_tangential_n: Option<f64>,
    pub(crate) force_source: Option<ForceSource>,
    /// Remaining stock through each cell center, immediately after this operation.
    #[serde(skip)]
    pub(crate) remaining: Vec<Vec<[f64; 2]>>,
    #[serde(skip)]
    pub(crate) cell_area_mm2: f64,
}

/// Regular time samples cover long cuts. Separate systematic samples for each
/// move class keep short links, plunges and clearance moves in the comparison.
fn positions(chords: &[Chord], seconds: f64, length: f64, radius: f64) -> Vec<(usize, f64)> {
    let count = ((length / (radius * 0.4)).ceil() as usize).clamp(TRACE_BINS, TIME_SAMPLES);
    let mut samples = Vec::new();
    for i in 0..count {
        let time = seconds * (i as f64 + 0.5) / count as f64;
        let row = chords
            .partition_point(|c| c.start + c.duration < time)
            .min(chords.len() - 1);
        samples.push((
            row,
            ((time - chords[row].start) / chords[row].duration).clamp(0., 1.),
        ));
    }
    for kind in [
        MoveKind::Cut,
        MoveKind::Plunge,
        MoveKind::Lead,
        MoveKind::Link,
        MoveKind::Retract,
        MoveKind::Rapid,
        MoveKind::Shift,
    ] {
        let rows: Vec<_> = chords
            .iter()
            .enumerate()
            .filter(|(_, c)| c.kind == kind)
            .map(|(i, _)| i)
            .collect();
        let n = rows.len().min(PER_KIND);
        for s in 0..n {
            let i = (2 * s + 1) * rows.len() / (2 * n);
            samples.push((rows[i], 0.5));
        }
    }
    samples.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    samples.dedup();
    samples
}

/// Phase-summed chip section at the outside radius. For a side edge
/// dA = fz * depth * cos(phi) * horizontal feed fraction. The end edge's
/// contribution is weighted by local r/R, equivalent to torque at the rim.
/// Windowed angular averages from the engagement engine define the flute bins.
fn peak_section(
    e: &chipwise_engagement::Engagement,
    sectors: usize,
    flutes: usize,
    fz: f64,
    radius: f64,
) -> f64 {
    let phases = sectors / flutes;
    let mut area = vec![0.; phases];
    if let Some(bands) = &e.sectors {
        for s in bands {
            let bin =
                (((s.start_deg + 180.) / 360. * sectors as f64).round() as usize).min(sectors - 1);
            area[bin % phases] += fz * s.swept_area_mm2_per_rad / radius;
        }
    }
    area.into_iter().fold(0., f64::max)
}

pub(crate) fn assess_slotting(
    plan: &Planned,
    op_id: &str,
    check: &impl Fn() -> Result<(), String>,
) -> Result<Slotting, String> {
    slotting::from_plan(plan, op_id, check)
}

pub(crate) fn score(
    planned: &Planned,
    op_id: &str,
    slots: &mut Option<Slotting>,
    check: &impl Fn() -> Result<(), String>,
) -> Result<Score, String> {
    let path = path(planned, op_id)?;
    let source = planned
        .job
        .operations
        .iter()
        .find(|o| o.id == op_id)
        .and_then(|op| {
            let calibrated_tool = op.calculated.as_ref()?["tool"].as_str()?;
            let setup = planned
                .programs
                .iter()
                .find(|setup| setup.setup == op.setup)?;
            if setup
                .motions
                .iter()
                .filter(|m| m.operation == op_id && !m.kind.is_rapid())
                .any(|m| m.tool != calibrated_tool)
            {
                return None;
            }
            ForceSource::for_operation(&planned.job, op)
        });
    score_path(path, source, slots, check)
}

fn score_path(
    path: Path,
    mut source: Option<ForceSource>,
    slots: &mut Option<Slotting>,
    check: &impl Fn() -> Result<(), String>,
) -> Result<Score, String> {
    let Path {
        stock,
        geometries,
        moves,
        selected,
        seconds,
        length,
        cutter,
        ..
    } = path;
    let flutes = cutter.flutes;
    // Equal-width angular bins; an exact integer number of bins per tooth pitch.
    let sectors = 4 * flutes * 12_usize.div_ceil(flutes);
    let settings = Settings {
        angular_step_deg: 360. / sectors as f64 * (1. + 1e-12),
        profile_bands: 12,
    };
    let samples = positions(&selected, seconds, length, cutter.tool.radius);
    let model = EngagementModel::with_geometries(vec![stock], moves, settings, geometries)?;
    if slots.is_none() {
        *slots = Some(slotting::measure(&model, &selected, cutter, check)?);
    }
    let mut peak = 0.;
    let mut peak_move = 0;
    let mut peak_point = [0.; 3];
    let mut angle: f64 = 0.;
    let mut trace = vec![0_f64; TRACE_BINS];
    let mut max_force = source.as_ref().map(|_| 0_f64);
    for &(idx, fraction) in &samples {
        let chord = &selected[idx];
        let e = model.sample_detailed(chord.index, fraction)?;
        if e.status != Status::Ok {
            return Err(format!(
                "Unresolved engagement at motion {}",
                chord.native_id
            ));
        }
        if e.rapid_contact == Some(true) {
            return Err(format!(
                "Sampled rapid contact at motion {}",
                chord.native_id
            ));
        }
        if chord.kind.is_rapid() {
            continue;
        }
        let fz = chord.feed / chord.rpm / flutes as f64;
        let area = peak_section(&e, sectors, flutes, fz, cutter.tool.radius);
        if let Some(basis) = source.as_ref() {
            max_force = max_force
                .zip(basis.mean_tangential_n(
                    e.swept_area_mm2.ok_or("Missing sampled swept area")?,
                    chord.feed,
                    chord.rpm,
                    cutter.tool.radius * 2.,
                ))
                .map(|(prior, value)| prior.max(value));
        }
        let bin = (((chord.start + fraction * chord.duration) / seconds * TRACE_BINS as f64)
            as usize)
            .min(TRACE_BINS - 1);
        trace[bin] = trace[bin].max(area);
        angle = angle.max(e.angle_deg.unwrap_or(0.));
        if area > peak {
            peak = area;
            peak_move = chord.native_id;
            let m = &model.stock().moves()[chord.index];
            peak_point = std::array::from_fn(|i| m.from[i] + fraction * (m.to[i] - m.from[i]));
        }
    }
    if peak <= 0. {
        return Err("No sampled roughing move removed material".into());
    }
    if max_force.is_none() {
        source = None;
    }
    let dx = (stock.max[0] - stock.min[0]) / STOCK_GRID as f64;
    let dy = (stock.max[1] - stock.min[1]) / STOCK_GRID as f64;
    let mut remaining = Vec::with_capacity(STOCK_GRID * STOCK_GRID);
    for iy in 0..STOCK_GRID {
        for ix in 0..STOCK_GRID {
            let mut intervals = Vec::new();
            model.stock().try_intervals_into(
                stock.min[0] + (ix as f64 + 0.5) * dx,
                stock.min[1] + (iy as f64 + 0.5) * dy,
                model.stock().moves().len(),
                0.,
                stock.min[2],
                stock.max[2],
                &mut intervals,
            )?;
            remaining.push(intervals);
        }
    }
    Ok(Score {
        peak_chip_area_mm2: peak,
        peak_angle_deg: angle,
        peak_move,
        peak_point,
        seconds,
        samples: samples.len(),
        trace,
        max_sampled_mean_tangential_n: max_force,
        force_source: source,
        remaining,
        cell_area_mm2: dx * dy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use camlib::motion::SpindleDirection;
    use chipwise_cam::engagement_path::{Cutter, cutter};
    use chipwise_engagement::{
        Bounds, Move, Shape, Tool, descriptor::CutterDescriptors, geometry::GeometryCatalog,
    };

    pub(super) fn trial(path: &[(Point, Point, MoveKind)], target_start: usize, feed: f64) -> Path {
        let cutter = Cutter {
            tool: Tool {
                shape: Shape::Flat,
                radius: 2.,
                flute_length: 5.,
            },
            flutes: 2,
            end_mill: true,
        };
        let stock = Bounds {
            min: [-20., -10., -8.],
            max: [20., 10., 0.],
        };
        let mut moves = Vec::new();
        let mut selected = Vec::new();
        let mut seconds = 0.;
        let mut length = 0.;
        for (index, &(from, to, kind)) in path.iter().enumerate() {
            moves.push(Move {
                from,
                to,
                dir: 1,
                tool: Some(cutter.tool),
                rapid: kind.is_rapid(),
            });
            if index < target_start {
                continue;
            }
            let d: [f64; 3] = std::array::from_fn(|i| to[i] - from[i]);
            let dist = d[0].hypot(d[1]).hypot(d[2]);
            let dt = dist / feed * 60.;
            selected.push(Chord {
                index,
                native_id: 10 + index as u64,
                kind,
                feed,
                rpm: 3000.,
                spindle_direction: SpindleDirection::Cw,
                native_fraction_start: 0.,
                native_fraction_end: 1.,
                start: seconds,
                duration: dt,
            });
            seconds += dt;
            length += dist;
        }
        Path {
            stock,
            tool_id: "test".into(),
            geometries: GeometryCatalog::default(),
            moves,
            selected,
            seconds,
            length,
            cutter,
        }
    }

    #[test]
    fn catalog_override_retains_a_custom_cutters_void_and_rejects_inconsistent_dimensions() {
        let descriptors = CutterDescriptors::default();
        let mut geometry = GeometryCatalog::default();
        let mut spec = serde_json::json!({"type":"end_mill", "diameter":4., "flute_length":3., "flutes":2,
            "engagementGeometry":null, "engagement_geometry":{"shape":"bands",
            "bands":[{"bottom":1.,"top":3.,"radius":2.}]}});
        let resolved = cutter(&spec, &descriptors, &mut geometry).unwrap();
        assert!(!resolved.end_mill);
        let stock = Bounds {
            min: [-10.; 3],
            max: [10.; 3],
        };
        let movement = Move {
            from: [-1., 0., 0.],
            to: [1., 0., 0.],
            tool: Some(resolved.tool),
            dir: 1,
            rapid: false,
        };
        let model = EngagementModel::with_geometries(
            vec![stock],
            vec![movement],
            Settings::default(),
            geometry,
        )
        .unwrap();
        assert_eq!(
            model.stock().intervals(0., 0., 1, 0., -2., 4.),
            vec![[-2., 1.], [3., 4.]]
        );
        spec["engagement_geometry"] = serde_json::json!({"shape":"flat","radius":1.});
        assert!(cutter(&spec, &descriptors, &mut GeometryCatalog::default()).is_err());
    }

    #[test]
    fn scores_planned_bracket_roughing_after_facing() {
        let part = chipwise_cam::analyse_step(include_bytes!("../../../cam/samples/bracket.step"))
            .unwrap();
        let planned = chipwise_cam::plan(&part, chipwise_cam::Job::default()).unwrap();
        let op = planned
            .job
            .operations
            .iter()
            .find(|o| o.kind == "roughing")
            .unwrap();
        let baseline = score(&planned, &op.id, &mut None, &|| Ok(())).unwrap();
        assert!(baseline.peak_chip_area_mm2 > 0. && baseline.peak_angle_deg > 0.);
        assert!(baseline.samples >= TRACE_BINS);
        let native = planned
            .programs
            .iter()
            .find(|p| p.setup == op.setup)
            .unwrap();
        assert!(
            native
                .motions
                .iter()
                .any(|m| m.id == baseline.peak_move && m.operation == op.id)
        );
        assert!(baseline.remaining.iter().any(|s| !s.is_empty()));
    }

    #[test]
    fn full_slot_and_shallow_slot_keep_the_same_angle_but_scale_chip_section_with_depth_and_feed() {
        for (depth, feed) in [(2., 600.), (0.04, 600.), (2., 1200.)] {
            let program = [([-8., 0., -depth], [8., 0., -depth], MoveKind::Cut)];
            let score = score_path(trial(&program, 0, feed), None, &mut None, &|| Ok(())).unwrap();
            assert_eq!(score.peak_move, 10);
            assert_eq!(score.peak_point[2], -depth);
            assert!((score.peak_angle_deg - 180.).abs() < 1e-10);
            // Sector-average of cos(theta) in the hottest sampled 7.5° bin.
            let step = 2. * std::f64::consts::PI / 48.;
            let expected = depth * feed / 6000. * step.sin() / step;
            assert!((score.peak_chip_area_mm2 - expected).abs() < 1e-10);
            assert!((score.seconds - 16. / feed * 60.).abs() < 1e-10);
            assert_eq!(score.samples, 81);
            assert_eq!(score.trace.len(), TRACE_BINS);
        }
    }

    #[test]
    fn plunge_loads_the_end_teeth_and_repeating_that_path_is_air() {
        let plunge = ([0., 0., 2.], [0., 0., -2.], MoveKind::Plunge);
        let score = score_path(trial(&[plunge], 0, 600.), None, &mut None, &|| Ok(())).unwrap();
        assert_eq!(score.peak_angle_deg, 0.);
        // 2 flutes × 0.1 mm/passage × 2 mm radius/2 end-face weight.
        assert!((score.peak_chip_area_mm2 - 0.2).abs() < 1e-10);
        let repeat = score_path(trial(&[plunge, plunge], 1, 600.), None, &mut None, &|| {
            Ok(())
        })
        .unwrap_err();
        assert!(repeat.contains("No sampled roughing move"));
    }

    #[test]
    fn sampled_rapid_collision_rejects_candidate_and_coverage_uses_target_end_stock() {
        let cut = ([-8., 0., -2.], [8., 0., -2.], MoveKind::Cut);
        let score = score_path(trial(&[cut], 0, 600.), None, &mut None, &|| Ok(())).unwrap();
        assert_eq!(score.remaining.len(), STOCK_GRID.pow(2));
        assert!(score.remaining.iter().any(|c| c == &vec![[-8., -2.]]));
        assert!(score.remaining.iter().any(|c| c == &vec![[-8., 0.]]));
        let rapid = ([-8., 5., -2.], [8., 5., -2.], MoveKind::Rapid);
        assert!(
            score_path(trial(&[cut, rapid], 0, 600.), None, &mut None, &|| Ok(()))
                .unwrap_err()
                .contains("rapid contact")
        );
    }
}
