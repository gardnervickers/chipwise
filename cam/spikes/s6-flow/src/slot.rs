use super::*;

pub(super) fn inset_closed_slots(
    nominal: &Paths64,
    mut inset: Paths64,
    blank: &Paths64,
    radius: f64,
    step: f64,
) -> Paths64 {
    let blocked = offset(blank, radius + WALL_MARGIN, EndType::Polygon);
    for component in pocket::components(nominal) {
        if component.len() == 1
            && closed::is_slot(&component, radius, step)
            && area_paths(&difference_64(&component, &blocked, FillRule::NonZero))
                <= (SAG * GRID).powi(2)
        {
            // A slot follows the legal rail directly. Preserve its polygon
            // error allowance without the extra offset used for turning bands.
            inset = difference_64(&inset, &component, FillRule::NonZero);
            inset.extend(offset(&component, -SAG, EndType::Polygon));
        }
    }
    inset
}

/// Follow the same climb rail in each thin layer, opening each layer at the
/// cleared bore before advancing into stock. The floor layer owns the planar sweep.
pub(super) fn cut(
    flow: &mut Flow<'_>,
    entry: &Helix,
    radial_aim: f64,
    span: SlotStep,
    entries: &mut Vec<Helix>,
) -> Option<usize> {
    let radius = flow.level.tool_radius;
    let stepdown = span.top_mm - span.depth_mm;
    let max_axial = stepdown * radial_aim / (2.0 * radius);
    let layers = (stepdown / max_axial).ceil();
    if !layers.is_finite() || layers < 2.0 || stepdown / layers < 0.0001 {
        return None;
    }

    let (path, orbit) = rail_from_bore(flow, entry)?;
    let mut pass = sample_pass(
        &path,
        &Region::new(&flow.live),
        &flow.directions,
        radius,
        false,
        false,
    );
    let orbit_path = orbit.iter().copied().map(scaled).collect();
    let mut stock = difference_64(&flow.live, &sweep(&orbit_path, radius), FillRule::NonZero);
    for (index, edge) in sampled(&path).windows(2).enumerate() {
        let engagement = edge_contact(&Region::new(&stock), &flow.directions, edge, radius);
        pass.engagement_rad[index + 1] =
            engagement.total() as f64 * (TAU / 2.0) / ANGLE_SAMPLES as f64;
        pass.radial_depth_mm[index + 1] = radius * (1.0 - pass.engagement_rad[index + 1].cos());
        stock = difference_64(&stock, &sweep(&edge.to_vec(), radius), FillRule::NonZero);
    }
    flow.live = difference_64(&flow.live, &sweep(&path, radius), FillRule::NonZero);
    entries.push(Helix {
        before_pass: flow.passes.len(),
        orbit,
        ..entry.clone()
    });
    let layers = layers as usize;
    let mut top_mm = span.top_mm;
    for layer in 1..=layers {
        let depth_mm = if layer == layers {
            span.depth_mm
        } else {
            span.top_mm - stepdown * layer as f64 / layers as f64
        };
        pass.slot_step = Some(SlotStep { top_mm, depth_mm });
        flow.passes.push(pass.clone());
        top_mm = depth_mm;
    }
    Some(layers)
}

fn rail_from_bore(flow: &Flow<'_>, entry: &Helix) -> Option<(Path64, Vec<Point>)> {
    let [boundary] = flow.domain.as_slice() else {
        return None;
    };
    let mut rail = boundary.clone();
    rail.push(rail[0]);
    let mut rail = sampled(&rail);
    remove_short_chords(&mut rail);
    if rail.len() < 4 {
        return None;
    }
    rail.pop();
    let turn = &entry.orbit[..entry.orbit.len() - 1];
    let orbit: Path64 = entry.orbit.iter().copied().map(scaled).collect();
    let radius = flow.level.tool_radius;
    let stock = Region::new(&flow.live);
    let mut best = None;
    let mut best_score = f64::INFINITY;
    for (seam, &start) in rail.iter().enumerate() {
        let target = mm(start);
        let tangent = direction(target, mm(rail[(seam + 1) % rail.len()]));
        for (phase, &anchor) in turn.iter().enumerate() {
            let span = distance(anchor, target);
            if span < MIN_CHORD {
                continue;
            }
            let heading = direction(anchor, target);
            let score = span + radius * (1.0 - dot(heading, tangent));
            if score >= best_score || dot(heading, tangent) < 0.85 {
                continue;
            }
            let lead = vec![orbit[phase], start];
            let clipped = clip_open(&lead, &flow.domain).ok()?;
            if clipped.iter().map(pocket::length).sum::<f64>() < span - SAG {
                continue;
            }
            if sampled(&lead).windows(2).any(|edge| {
                let c = edge_contact(&stock, &flow.directions, edge, radius);
                c.left > c.right
            }) {
                continue;
            }
            best_score = score;
            best = Some((seam, phase));
        }
    }
    let (seam, phase) = best?;
    rail.rotate_left(seam);
    rail.push(rail[0]);
    rail.insert(0, orbit[phase]);
    rail = ramer_douglas_peucker(&rail, MIN_CHORD * GRID / 20.0);
    let mut orbit = turn.to_vec();
    orbit.rotate_left(phase);
    orbit.push(orbit[0]);
    Some((rail, orbit))
}
