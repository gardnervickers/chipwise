use std::{collections::BTreeMap, f64::consts::PI, fmt::Write as _, fs, path::Path};

use chipwise_camcheck::{
    Case,
    gate::{Gate, Location},
    sweep::Motion,
};
use chipwise_geom::{Point2, Point3, Unit3};
use chipwise_sim::{
    stock::{
        Settings, Simulation,
        planning::{self, EngagementReplay, ProfileSlab, SlabRadius},
    },
    tool::{Component, Tool, ToolKind},
};
use chipwise_toolpath::{Move, MoveKind, Span, Toolpath};
use serde::Serialize;

use crate::{Bounds, Job, Operation, Part};

use super::parameter;

const LEVEL_EPSILON: f64 = 5e-5;
const ORBIT_SWEEP_DEG: f64 = 300.0;
const STOCK_EDGE_BAND_MM: f64 = 8.0;

fn moves(path: &Toolpath) -> impl Iterator<Item = &Move> {
    path.spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { axis, moves } => {
                assert_eq!(*axis, Unit3::Z, "the STEP sample setup is top");
                Some(moves.as_slice())
            }
            Span::Event(_) => None,
            _ => panic!("top roughing should use constant-axis moves"),
        })
        .flatten()
}

pub(super) fn canonical_point_count(path: &Toolpath) -> usize {
    moves(path).count() + 1
}

pub(super) fn cut_levels(path: &Toolpath) -> Vec<f64> {
    let mut levels: Vec<f64> = Vec::new();
    for motion in moves(path).filter(|motion| motion.kind == MoveKind::Cut) {
        let z = motion.curve.end().z;
        assert!(
            (z - motion.curve.start().z).abs() < LEVEL_EPSILON,
            "Cut changed depth"
        );
        if !levels
            .last()
            .is_some_and(|last| (last - z).abs() < LEVEL_EPSILON)
        {
            levels.push(z);
        }
    }
    levels
}

#[derive(Serialize)]
pub(super) struct Geometry {
    pub min_radius_mm: Option<f64>,
    pub side_orbits: usize,
    pub min_first_air_mm: Option<f64>,
    pub failures: Vec<String>,
}

pub(super) fn geometry(
    job: &Job,
    operation: &Operation,
    stock: Bounds,
    path: &Toolpath,
    levels: &[f64],
    radius: f64,
    mold: bool,
) -> Geometry {
    let mut failures = Vec::new();
    let stepdown = parameter(operation, "stepdown_mm").unwrap();
    let floor = parameter(operation, "floor_z_mm").unwrap()
        + parameter(operation, "bottom_allowance_mm")
            .unwrap_or(job.prefs.finish_allowance.values().1)
        + stock.max[2];
    check_schedule(stock.max[2], floor, stepdown, levels, mold, &mut failures);

    let cut = |motion: &Move| motion.kind == MoveKind::Cut;
    let previous = std::iter::once(None).chain(moves(path).map(Some));
    let mut min_radius = f64::INFINITY;
    let mut last_level = f64::INFINITY;
    let mut min_first_air = f64::INFINITY;

    let mut prior_points: [Option<Point2>; 2] = [None, None];
    for (prior, motion) in previous.zip(moves(path)) {
        if !cut(motion) {
            prior_points = [None, None];
            continue;
        }

        let from = motion.curve.start();
        if (from.z - last_level).abs() > LEVEL_EPSILON {
            last_level = from.z;
            min_first_air = min_first_air.min(blank_gap(from.truncate(), stock));
        }
        let continuous = prior.is_some_and(|prior_move| {
            cut(prior_move) && prior_move.curve.end().distance(from) < LEVEL_EPSILON
        });
        if !continuous {
            prior_points = [None, None];
        }

        for point in motion.curve.flatten(0.002) {
            let xy = point.truncate();
            if prior_points[1].is_some_and(|last| last.distance(xy) < 1e-7) {
                continue;
            }
            if let [Some(a), Some(b)] = prior_points {
                min_radius = min_radius.min(turn_geometry(a, b, xy).0);
            }
            prior_points = [prior_points[1], Some(xy)];
        }
    }
    let side_orbits = count_side_orbits(path, radius, stock);
    if min_radius < radius * 0.5 - LEVEL_EPSILON {
        failures.push(format!("cutting radius {min_radius:.4} mm is below R/2"));
    }
    if mold && min_first_air < radius - LEVEL_EPSILON {
        failures.push(format!(
            "a mold level starts {min_first_air:.4} mm from the blank, within the {radius:.4} mm cutter footprint"
        ));
    }
    if mold && side_orbits > 0 {
        failures.push(format!(
            "{side_orbits} sub-radius orbits within {STOCK_EDGE_BAND_MM} mm of mold stock boundary"
        ));
    }
    Geometry {
        min_radius_mm: min_radius.is_finite().then_some(min_radius),
        side_orbits,
        min_first_air_mm: min_first_air.is_finite().then_some(min_first_air),
        failures,
    }
}

fn turn_geometry(a: Point2, b: Point2, c: Point2) -> (f64, f64, Option<Point2>) {
    let u = b - a;
    let v = c - b;
    let cross = u.perp_dot(v);
    let dot = u.dot(v);
    let turn = cross.atan2(dot);
    if cross.abs() <= 1e-12 * u.length() * v.length() {
        return (if dot >= 0.0 { f64::INFINITY } else { 0.0 }, turn, None);
    }
    let w = c - a;
    let radius = u.length() * v.length() * w.length() / (2.0 * cross.abs());
    let center =
        a + (u.perp() * w.length_squared() - w.perp() * u.length_squared()) / (2.0 * cross);
    (radius, turn, Some(center))
}

fn count_side_orbits(path: &Toolpath, radius: f64, stock: Bounds) -> usize {
    let mut orbits = 0;
    let mut sweep = 0.0_f64;
    let mut prior_points: [Option<Point2>; 2] = [None, None];
    for motion in moves(path) {
        // A helix used in place of an air approach is still an orbit.
        if !motion.kind.is_cutting() {
            prior_points = [None, None];
            sweep = 0.0;
            continue;
        }
        for point in motion.curve.flatten(0.002) {
            let xy = point.truncate();
            if prior_points[1].is_some_and(|last| last.distance(xy) < 1e-7) {
                continue;
            }
            if let [Some(a), Some(b)] = prior_points {
                let (r, turn, center) = turn_geometry(a, b, xy);
                // Classify the orbit by its centre so it remains detected
                // when part of its circumference extends past the band.
                if r < radius && center.is_some_and(|center| near_blank_edge(center, stock)) {
                    if sweep.signum() != turn.signum() {
                        sweep = 0.0;
                    }
                    sweep += turn.to_degrees();
                    if sweep.abs() >= ORBIT_SWEEP_DEG {
                        orbits += 1;
                        sweep = 0.0;
                    }
                } else {
                    sweep = 0.0;
                }
            }
            prior_points = [prior_points[1], Some(xy)];
        }
    }
    orbits
}

fn check_schedule(
    top: f64,
    floor: f64,
    stepdown: f64,
    levels: &[f64],
    all_have_material: bool,
    failures: &mut Vec<String>,
) {
    if levels
        .last()
        .is_none_or(|last| (*last - floor).abs() > LEVEL_EPSILON)
    {
        failures.push(format!(
            "last cut is {:?}, expected rough floor {floor:.4} mm",
            levels.last()
        ));
    }
    if !all_have_material {
        return;
    }
    let mut previous = top;
    for &level in levels {
        let expected = (previous - stepdown).max(floor);
        if (level - expected).abs() > LEVEL_EPSILON || previous <= level {
            failures.push(format!(
                "level {level:.4} mm after {previous:.4} mm, expected {expected:.4} mm at {stepdown:.4} mm stepdown"
            ));
        }
        previous = level;
    }
}

fn blank_gap(p: Point2, stock: Bounds) -> f64 {
    p.distance(p.clamp(
        Point2::new(stock.min[0], stock.min[1]),
        Point2::new(stock.max[0], stock.max[1]),
    ))
}

fn near_blank_edge(p: Point2, stock: Bounds) -> bool {
    let lo = Point2::new(stock.min[0], stock.min[1]);
    let hi = Point2::new(stock.max[0], stock.max[1]);
    let distance = if p.cmpge(lo).all() && p.cmple(hi).all() {
        (p - lo).min(hi - p).min_element()
    } else {
        blank_gap(p, stock)
    };
    distance <= STOCK_EDGE_BAND_MM
}

fn in_blank(p: Point3, stock: Bounds) -> bool {
    p.cmpge(Point3::from_array(stock.min)).all() && p.cmple(Point3::from_array(stock.max)).all()
}

#[derive(Serialize)]
pub(super) struct Engagement {
    #[serde(skip)]
    history: EngagementReplay,
    #[serde(skip)]
    level_end_times: Vec<(f64, f64)>,
    pub max_deg: f64,
    pub p95_deg: f64,
    pub mean_abs_error_deg: f64,
    pub samples: usize,
    pub worst_line: Option<usize>,
    pub lifts: usize,
    pub lift_time_s: f64,
    pub air_cut_fraction: f64,
    pub enclosed_ramps: usize,
    pub entry_violations: usize,
}

pub(super) fn engagement(
    case: &Case,
    tool: &Tool,
    motion: &Motion,
    lines: &[usize],
    stock: Bounds,
    target: f64,
) -> Engagement {
    assert_eq!(tool.kind, ToolKind::Flat);
    let radius = tool.diameter / 2.0;
    let profile = ProfileSlab {
        z: [0.0, tool.flute_length.min(tool.stickout)],
        radius: SlabRadius::Linear {
            low: radius,
            high: radius,
        },
        component: Component::Cutter,
    };
    // The temporal queries use the simulator's exact translated-slab
    // envelopes. The simulator grid only has to cover the input blank.
    let history = planning::sweep(
        &motion.moves,
        case.stock,
        &BTreeMap::from([(tool.number, vec![profile])]),
        Settings {
            spacing: Some(0.5),
            finish_tolerance: case.tolerance_mm,
        },
        None,
    )
    .unwrap()
    .stock
    .engagement_replay();

    let mut evidence = Engagement {
        history,
        level_end_times: Vec::new(),
        max_deg: 0.0,
        p95_deg: 0.0,
        mean_abs_error_deg: 0.0,
        samples: 0,
        worst_line: None,
        lifts: 0,
        lift_time_s: 0.0,
        air_cut_fraction: 0.0,
        enclosed_ramps: 0,
        entry_violations: 0,
    };
    let mut histogram = [0.0; 181];
    let mut cut_length = 0.0;
    let mut air_s = 0.0;
    let mut cut_s = 0.0;
    let mut previous = None;
    let mut classified_ramp = false;
    for ((origin, timed), &line) in motion.origins.iter().zip(&motion.moves).zip(lines) {
        let duration = timed.t1 - timed.t0;
        if origin.kind == MoveKind::Retract {
            evidence.lifts += usize::from(previous != Some(MoveKind::Retract));
            evidence.lift_time_s += duration;
        }
        let from = origin.from.tip;
        let to = origin.to.tip;
        let direction = (to - from).truncate();
        if origin.kind != MoveKind::Ramp {
            classified_ramp = false;
        } else if !classified_ramp && from.z > to.z + 1e-7 && to.z < stock.max[2] {
            let gap = blank_gap(to.truncate(), stock);
            if gap == 0.0 && !near_blank_edge(to.truncate(), stock) {
                evidence.enclosed_ramps += 1;
            } else if gap < radius && near_blank_edge(to.truncate(), stock) {
                evidence.entry_violations += 1;
            }
            classified_ramp = true;
        }
        if origin.kind == MoveKind::Plunge && from.z > to.z && to.z < stock.max[2] {
            let p = from.lerp(to, 0.5);
            let has_material = |point: Point3| {
                in_blank(point, stock)
                    && !evidence.history.removed_before(point.to_array(), timed.t0)
            };
            let disk_touches_stock = has_material(p)
                || (0..18).any(|i| {
                    let angle = f64::from(i) * 2.0 * PI / 18.0;
                    let (sin, cos) = angle.sin_cos();
                    has_material(p + (0.95 * radius * Point2::new(cos, sin)).extend(0.0))
                });
            if disk_touches_stock {
                evidence.entry_violations += 1;
            }
        }
        previous = Some(origin.kind);

        if origin.kind == MoveKind::Cut {
            if let Some(last) = evidence
                .level_end_times
                .last_mut()
                .filter(|(z, _)| (*z - to.z).abs() < LEVEL_EPSILON)
            {
                last.1 = timed.t1;
            } else {
                evidence.level_end_times.push((to.z, timed.t1));
            }
        }
        let flat_cut = matches!(origin.kind, MoveKind::Cut | MoveKind::Lead)
            && (to.z - from.z).abs() < LEVEL_EPSILON;
        let length = direction.length();
        if !flat_cut || length < 1e-7 {
            continue;
        }
        let heading = direction / length;
        let probes = (length / 0.20).ceil() as usize;
        // Include the beginning for peak detection. Use interval midpoints
        // with length weights for p95 and time weights for air cutting.
        for probe in 0..=probes {
            let fraction = if probe == 0 {
                0.0
            } else {
                (probe as f64 - 0.5) / probes as f64
            };
            let tip = from.lerp(to, fraction);
            let time = timed.t0 + duration * fraction;
            let angle = leading_contact(heading, |outward| {
                let p = tip + (radius * outward).extend(1e-4);
                in_blank(p, stock) && !evidence.history.removed_before(p.to_array(), time)
            });
            if f64::from(angle) > evidence.max_deg {
                evidence.max_deg = f64::from(angle);
                evidence.worst_line = Some(line);
            }
            if probe > 0 {
                histogram[angle as usize] += length / probes as f64;
                evidence.samples += 1;
                cut_length += length / probes as f64;
                cut_s += duration / probes as f64;
                if angle == 0 {
                    air_s += duration / probes as f64;
                }
            }
        }
    }
    evidence.air_cut_fraction = if cut_s > 0.0 { air_s / cut_s } else { 0.0 };
    if cut_length > 0.0 {
        let mut distance = 0.0;
        let mut percentile = None;
        for (angle, length) in histogram.into_iter().enumerate() {
            distance += length;
            evidence.mean_abs_error_deg += (angle as f64 - target).abs() * length / cut_length;
            if distance >= 0.95 * cut_length {
                percentile.get_or_insert(angle as f64);
            }
        }
        evidence.p95_deg = percentile.unwrap();
    }
    evidence
}

fn leading_contact(heading: Point2, mut material: impl FnMut(Point2) -> bool) -> u8 {
    (0..180)
        .filter(|&i| {
            let angle = (f64::from(i) + 0.5) * PI / 180.0 - PI / 2.0;
            let (sin, cos) = angle.sin_cos();
            material(cos * heading + sin * heading.perp())
        })
        .count() as u8
}

#[derive(Serialize)]
pub(super) struct Wall {
    pub surface_samples: usize,
    pub uncleared_samples: usize,
    pub allowance_breaches: usize,
    pub step_wall_samples: usize,
    pub uncleared_step_wall_samples: usize,
    pub step_wall_allowance_breaches: usize,
    pub failures: Vec<String>,
}

pub(super) fn mold_wall(
    part: &Part,
    job: &Job,
    operation: &Operation,
    stock: Bounds,
    levels: &[f64],
    engagement: &Engagement,
) -> Wall {
    let radial = parameter(operation, "radial_allowance_mm")
        .unwrap_or(job.prefs.finish_allowance.values().0);
    let max_x = part.bbox.max[0];
    // +X is the mold's continuous straight exterior wall. Probe the usable
    // length away from the two corner transitions at the end of EACH level.
    let y0 = part.bbox.min[1] + 8.0;
    let y1 = part.bbox.max[1] - 8.0;
    let count = ((y1 - y0) / 0.5).floor() as usize;
    let mut wall = Wall {
        surface_samples: 0,
        uncleared_samples: 0,
        allowance_breaches: 0,
        step_wall_samples: 0,
        uncleared_step_wall_samples: 0,
        step_wall_allowance_breaches: 0,
        failures: Vec::new(),
    };
    let [bottom, top] = [part.bbox.max[2] - 10.0, part.bbox.max[2]];
    // The generator lifts the right half 10 mm above the left. Its cut
    // box is 0.01 mm wider than a half blank, putting this wall 0.005 mm
    // right of centre. Skip the middle of the wall next to the dome.
    let step_x = part.bbox.min[0].midpoint(max_x) + 0.005;
    let mid_y = part.bbox.min[1].midpoint(part.bbox.max[1]);
    let bottom_allowance = parameter(operation, "bottom_allowance_mm")
        .unwrap_or(job.prefs.finish_allowance.values().1);
    for &level in levels {
        let time = engagement
            .level_end_times
            .iter()
            .find(|(z, _)| (*z - level).abs() < LEVEL_EPSILON)
            .map(|(_, time)| *time)
            .unwrap_or_else(|| panic!("No posted cutting at model level {level:.5} mm"));
        let z = level + 1e-4;
        if z > top || z < stock.min[2] {
            continue;
        }
        for index in 0..=count {
            let y = y0 + 0.5 * index as f64;
            let outside = [max_x + radial + job.finish_tolerance_mm, y, z];
            assert!(in_blank(outside.into(), stock));
            let kept = [max_x + (radial - job.finish_tolerance_mm).max(0.0), y, z];
            wall.surface_samples += 1;
            wall.uncleared_samples +=
                usize::from(!engagement.history.removed_before(outside, time));
            wall.allowance_breaches +=
                usize::from(engagement.history.removed_before(kept, f64::INFINITY));
            if z > bottom + bottom_allowance && (y - mid_y).abs() >= 16.0 {
                let outside = [step_x - radial - job.finish_tolerance_mm, y, z];
                let kept = [step_x - (radial - job.finish_tolerance_mm).max(0.0), y, z];
                wall.step_wall_samples += 1;
                wall.uncleared_step_wall_samples +=
                    usize::from(!engagement.history.removed_before(outside, time));
                wall.step_wall_allowance_breaches +=
                    usize::from(engagement.history.removed_before(kept, f64::INFINITY));
            }
        }
    }
    if wall.surface_samples == 0 || wall.uncleared_samples > 0 {
        wall.failures.push(format!(
            "mold +X wall has {} of {} probes with excess above the allowance and tolerance",
            wall.uncleared_samples, wall.surface_samples,
        ));
    }
    if wall.allowance_breaches > 0 {
        wall.failures.push(format!(
            "mold +X wall removes the radial allowance at {} probes",
            wall.allowance_breaches,
        ));
    }
    if wall.step_wall_samples == 0 || wall.uncleared_step_wall_samples > 0 {
        wall.failures.push(format!(
            "mold step wall has {} of {} probes with excess above the allowance and tolerance",
            wall.uncleared_step_wall_samples, wall.step_wall_samples,
        ));
    }
    if wall.step_wall_allowance_breaches > 0 {
        wall.failures.push(format!(
            "mold step wall removes the radial allowance at {} probes",
            wall.step_wall_allowance_breaches,
        ));
    }
    if engagement.enclosed_ramps == 0 {
        wall.failures
            .push("mold has no interior ramp or helical entry".into());
    }
    if engagement.entry_violations > 0 {
        wall.failures.push(format!(
            "mold has {} entries that ramp in the stock boundary band or plunge into stock",
            engagement.entry_violations,
        ));
    }
    wall
}

#[derive(Serialize)]
pub(super) struct CavityCoverage {
    pub gate: Gate,
    pub leftover_volume_mm3: f64,
    spherical_recess_max_mm: f64,
    drafted_pocket_max_mm: f64,
}

pub(super) fn mold_cavity_coverage(
    case: &Case,
    operation: &Operation,
    job: &Job,
    sim: &Simulation,
    spacing: f64,
) -> CavityCoverage {
    let allowance = parameter(operation, "bottom_allowance_mm")
        .unwrap_or(job.prefs.finish_allowance.values().1);
    let limit = allowance + case.tolerance_mm + 2.0 * spacing;
    let bounds = case.part.bounds();
    let centre = bounds.center().truncate();
    let spherical_recess = centre + Point2::new(25.0, 10.0);
    let drafted_pocket = centre + Point2::new(30.0, -22.0);
    let inside_draft = |xy: Point2| {
        (xy - drafted_pocket)
            .abs()
            .cmple(Point2::new(7.0, 2.0))
            .all()
    };
    // Inspect the central, upward-facing interior of each sample cavity.
    // The mask excludes the unmachined stock skin above the mold's top face
    // and keeps cavity residue even when it connects to a larger stock region.
    let regions = sim.leftover_where(|point, hit| {
        let xy = Point2::new(point[0], point[1]);
        let inside_recess = xy.distance(spherical_recess) <= 7.0;
        point[2] < bounds.max.z - spacing
            && hit.normal[2] > 0.5
            && (inside_recess || inside_draft(xy))
    });
    // The masks are disjoint, so each grouped region lies inside one cavity.
    let mut drafted_pocket_max_mm = 0.0_f64;
    let mut spherical_recess_max_mm = 0.0_f64;
    for region in &regions {
        let maximum = if inside_draft(Point3::from_array(region.location).truncate()) {
            &mut drafted_pocket_max_mm
        } else {
            &mut spherical_recess_max_mm
        };
        *maximum = maximum.max(region.max_mm);
    }
    let worst = regions.iter().max_by(|a, b| a.max_mm.total_cmp(&b.max_mm));
    CavityCoverage {
        gate: Gate::at_most(
            "mold-cavity-coverage",
            "leftover_max_mm",
            Some(worst.map_or(0.0, |region| region.max_mm)),
            limit,
            worst.map(|region| Location::at(Point3::from_array(region.location))),
        ),
        leftover_volume_mm3: regions.iter().map(|region| region.volume_mm3).sum(),
        spherical_recess_max_mm,
        drafted_pocket_max_mm,
    }
}

pub(super) fn write_level_plots(output: &Path, path: &Toolpath, levels: &[f64], stock: Bounds) {
    if levels.is_empty() {
        return;
    }
    let travels: Vec<_> = moves(path).collect();
    let mut groups = vec![Vec::new(); levels.len()];
    let mut level_index = levels.len() - 1;
    // Keep the incoming link and lift with the cut they approach.
    for motion in travels.into_iter().rev() {
        if motion.kind == MoveKind::Cut {
            let z = motion.curve.end().z;
            level_index = levels
                .iter()
                .position(|level| (level - z).abs() < LEVEL_EPSILON)
                .unwrap();
        }
        groups[level_index].push(motion);
    }

    for (index, group) in groups.into_iter().enumerate() {
        let stock_width = stock.max[0] - stock.min[0];
        let stock_height = stock.max[1] - stock.min[1];
        let mut svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="940" height="680" viewBox="{} {} {} {}">
<title>Mold Z {:.3} mm. Blue cutting, amber links, gray rapids, green entry.</title>
<rect x="{}" y="{}" width="{stock_width}" height="{stock_height}" fill="#f7f8fa" stroke="#898d96" stroke-width="0.2"/>
"##,
            stock.min[0] - 16.0,
            -stock.max[1] - 16.0,
            stock_width + 32.0,
            stock_height + 32.0,
            levels[index],
            stock.min[0],
            -stock.max[1],
        );
        for motion in group.into_iter().rev() {
            let color = match motion.kind {
                MoveKind::Cut => "#1678bf",
                MoveKind::Link => "#c46e17",
                MoveKind::Rapid | MoveKind::Retract => "#858a97",
                _ => "#2b8758",
            };
            write!(
                &mut svg,
                r#"<polyline fill="none" stroke="{color}" stroke-width="0.19" points=""#
            )
            .unwrap();
            for p in motion.curve.flatten(0.02) {
                write!(&mut svg, "{:.3},{:.3} ", p.x, -p.y).unwrap();
            }
            writeln!(&mut svg, "\"/>").unwrap();
        }
        svg.push_str("</svg>\n");
        fs::write(output.join(format!("level-{:02}.svg", index + 1)), svg).unwrap();
    }
}

#[test]
fn leading_arc_recognizes_a_straight_45_degree_side_cut_and_a_slot() {
    let target = 45.0_f64.to_radians();
    for heading in [Point2::X, -Point2::X, Point2::new(0.6, 0.8)] {
        let occupied = |outward: Point2| outward.dot(heading.perp()) >= target.cos();
        assert_eq!(leading_contact(heading, occupied), 45);
        assert_eq!(leading_contact(heading, |_| true), 180);
    }
}

#[test]
fn omitted_level_fails_the_stepdown_gate() {
    let mut failures = Vec::new();
    check_schedule(9.0, 1.0, 2.0, &[7.0, 5.0, 3.0, 1.0], true, &mut failures);
    assert!(failures.is_empty());
    check_schedule(9.0, 1.0, 2.0, &[7.0, 3.0, 1.0], true, &mut failures);
    assert_eq!(failures.len(), 1);
    assert!(failures[0].contains("expected 5.0000 mm"));
}

#[test]
fn entry_orbit_is_classified_by_its_center() {
    use chipwise_geom::Curve3;
    use chipwise_toolpath::{Feed, OpId, ToolId};

    let stock = Bounds {
        min: [-57.0, -42.0, 0.0],
        max: [57.0, 42.0, 37.0],
    };
    for (y, expected) in [(-36.0, 1), (-32.0, 0)] {
        let center = Point3::new(0.0, y, 33.0);
        let start = center + 3.0 * Point3::Y;
        let end = start - 0.5 * Point3::Z;
        let path = Toolpath {
            op: OpId("side-entry".into()),
            tool: ToolId("flat-12".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve: Curve3::helix(start, end, center, Unit3::Z, 0, 1e-8).unwrap(),
                    kind: MoveKind::Ramp,
                    feed: Feed::PerMinute(300.0),
                    tag: Default::default(),
                }],
            }],
            tolerance: Default::default(),
        };
        assert_eq!(count_side_orbits(&path, 6.0, stock), expected);
    }
}
