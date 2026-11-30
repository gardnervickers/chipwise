use super::{DEFAULT_RESOLUTION, Draft, Instant, Simulations, Value, geometry, output};
use camlib::stock::Stock;

#[test]
fn three_axis_posted_stock_agrees_with_heightfield() {
    let mut failures = Vec::new();
    for (name, input) in [
        (
            "bracket.step",
            &include_bytes!("../../../../cam/samples/bracket.step")[..],
        ),
        (
            "manifold.step",
            &include_bytes!("../../../../cam/samples/manifold.step")[..],
        ),
        (
            "mold.step",
            &include_bytes!("../../../../cam/samples/mold.step")[..],
        ),
    ] {
        let part = chipwise_cam::analyse_step(input).unwrap();
        let mut draft = Draft::new(name, &part.sha256);
        let planned = chipwise_cam::plan(&part, draft.prepare(&part).unwrap()).unwrap();
        draft.reconcile(&planned);
        let setup = geometry::display_setup(&planned, None).unwrap()["id"]
            .as_str()
            .unwrap();
        let reference = chipwise_cam::planning_heightfield(&planned, setup).unwrap();
        let spec = reference.spec();
        let span: [f64; 3] = std::array::from_fn(|i| spec.max_mm[i] - spec.min_mm[i]);
        let spacing = 0.2f64.max(span.into_iter().reduce(f64::max).unwrap() / 256.);
        let tolerance = 2. * spacing;

        let simulations = Simulations::default();
        let start = Instant::now();
        let sim = simulations
            .get(1, setup, &part, &planned, &draft, &Value::Null)
            .unwrap();
        let elapsed = start.elapsed();
        assert!(
            !sim.motion.moves.is_empty() && sim.has_axial_stock_model(),
            "{name} {setup}: expected a nonempty axial posted program"
        );
        let start = Instant::now();
        let evidence = output::simulation_evidence(
            &part,
            &planned,
            &draft,
            &Value::Null,
            &simulations,
            1,
            |_| {},
        )
        .unwrap();
        let review_elapsed = start.elapsed();
        if name == "bracket.step" {
            let maximum = evidence["setups"][0]["leftover"]["inScopeMaxMm"]
                .as_f64()
                .unwrap();
            assert!(
                maximum <= tolerance,
                "{name}: scoped excess {maximum:.4} mm exceeds the slot-corner envelope"
            );
        }
        let native_evidence = chipwise_cam::simulate(&planned);
        let posted_review = output::format_verification(&part, &planned, &draft, 1, "", &evidence);
        let native_review =
            output::format_verification(&part, &planned, &draft, 1, "", &native_evidence);
        let actual_problems = comparable_problems(&posted_review);
        let expected_problems = comparable_problems(&native_review);
        if actual_problems != expected_problems {
            let additional: Vec<_> = actual_problems
                .iter()
                .filter(|problem| !expected_problems.contains(problem))
                .take(5)
                .collect();
            let missing: Vec<_> = expected_problems
                .iter()
                .filter(|problem| !actual_problems.contains(problem))
                .take(5)
                .collect();
            failures.push(format!(
                "{name}: {} posted problems vs {} native. New examples {additional:?}; missing {missing:?}",
                actual_problems.len(),
                expected_problems.len(),
            ));
        }
        let start = Instant::now();
        let bytes = sim
            .volume(1, DEFAULT_RESOLUTION, simulations.canceled())
            .unwrap()
            .len();
        let volume_elapsed = start.elapsed();
        let actual: Vec<_> = (0..reference.cells().len())
            .map(|index| {
                sim.stock
                    .top_z(reference.cell_center(index).unwrap())
                    .unwrap_or(spec.min_mm[2])
            })
            .collect();
        let expected: Vec<_> = reference.cells().iter().map(|cell| cell.upper_mm).collect();

        // Exclude the XY stencil within two dexel spacings of a sampled steep
        // wall in either result. These primary XYZ setups have no side cuts,
        // undercuts, or transferred stock, so no design-based exclusions apply.
        let excluded = exclude_steep_walls(reference, &expected, &actual, tolerance);
        let mut errors: Vec<_> = expected
            .iter()
            .zip(&actual)
            .zip(&excluded)
            .filter_map(|((&expected, &actual), excluded)| {
                (!excluded).then_some((expected - actual).abs())
            })
            .collect();
        assert!(
            !errors.is_empty(),
            "{name} {setup}: no retained height cells"
        );
        errors.sort_unstable_by(f64::total_cmp);
        let percentile = |p: f64| errors[(p * errors.len() as f64).ceil() as usize - 1];
        let pass = errors.partition_point(|&error| error <= tolerance) as f64 / errors.len() as f64;
        let excluded_fraction = 1. - errors.len() as f64 / expected.len() as f64;

        // The separate volume check includes the wall cells. Camlib supplies
        // a bounded reference, so compare against the closest admissible value.
        let reference_volume = reference.volume();
        let lower = reference_volume.removed_lower_mm3;
        let upper = reference_volume.removed_upper_mm3;
        let removed = span.into_iter().product::<f64>() - sim.stock.summary.remaining_mm3;
        let reference_removed = removed.clamp(lower, upper);
        let volume_error = (removed - reference_removed).abs() / reference_removed;
        let midpoint = lower.midpoint(upper);
        let midpoint_error = (removed - midpoint).abs() / midpoint;

        eprintln!(
            "{name} {setup}: sim {elapsed:.3?}, verification after replay {review_elapsed:.3?}, {bytes} bytes in {volume_elapsed:.3?}, dexel spacing {spacing:.4} mm\n  {}/{}, {:.2}% excluded, {:.2}% within {tolerance:.4} mm; error p50 {:.4} p95 {:.4} p99 {:.4} max {:.4} mm\n  removed {removed:.3} mm³ vs camlib [{lower:.3}, {upper:.3}] mm³ ({:.3}% outside band, {:.3}% from midpoint)\n  max gouge {:.4} mm, {} collisions",
            errors.len(),
            expected.len(),
            excluded_fraction * 100.,
            pass * 100.,
            percentile(0.50),
            percentile(0.95),
            percentile(0.99),
            errors.last().unwrap(),
            volume_error * 100.,
            midpoint_error * 100.,
            sim.stock.summary.gouge_max_mm,
            sim.stock.summary.collisions,
        );
        if pass < 0.99 || !volume_error.is_finite() || volume_error > 0.01 {
            failures.push(format!(
                "{name} {setup}: {:.2}% within two spacings, {:.2}% volume error",
                pass * 100.,
                volume_error * 100.
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn comparable_problems(review: &Value) -> Vec<String> {
    let mut problems: Vec<_> = review["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|problem| {
            let mut row = problem.as_object().unwrap().clone();
            // The posted replay adds provenance to the same physical findings.
            for key in ["id", "t", "line", "source"] {
                row.remove(key);
            }
            Value::Object(row).to_string()
        })
        .collect();
    problems.sort_unstable();
    problems
}

fn exclude_steep_walls(
    reference: &Stock,
    expected: &[f64],
    actual: &[f64],
    radius: f64,
) -> Vec<bool> {
    let dims = reference.dimensions();
    let pitch = reference.cell_widths_mm();
    let reach = pitch.map(|step| (radius / step).ceil() as isize + 1);
    let mut excluded = vec![false; expected.len()];
    for (index, expected_height) in expected.iter().enumerate() {
        let cell = [index % dims[0], index / dims[0]];
        for axis in 0..2 {
            if cell[axis] + 1 == dims[axis] {
                continue;
            }
            let adjacent = index + if axis == 0 { 1 } else { dims[0] };
            let threshold = 2. * pitch[axis].max(radius / 2.);
            if (expected_height - expected[adjacent]).abs() <= threshold
                && (actual[index] - actual[adjacent]).abs() <= threshold
            {
                continue;
            }
            for dy in -reach[1]..=reach[1] {
                for dx in -reach[0]..=reach[0] {
                    // The wall witness is the midpoint of the sampled jump.
                    let mut offset = [dx as f64, dy as f64];
                    offset[axis] -= 0.5;
                    if (offset[0] * pitch[0]).hypot(offset[1] * pitch[1]) <= radius
                        && let Some(x) = cell[0].checked_add_signed(dx).filter(|&x| x < dims[0])
                        && let Some(y) = cell[1].checked_add_signed(dy).filter(|&y| y < dims[1])
                    {
                        excluded[y * dims[0] + x] = true;
                    }
                }
            }
        }
    }
    excluded
}
