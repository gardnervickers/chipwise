//! Geometric readback for signed XY diameter deltas on profile cuts.

use std::f64::consts::TAU;

use crate::contract::{Arc, CutterCompensation, Plane, Segment, SegmentKind, Xyz};
use crate::geometry::ArcPath;

use super::{Interpreter, MILLIMETERS_PER_INCH, finite_point, lex::Problem};

pub(super) const GUARD_PREFIX: &str = "#<chipwise_wear> = ";
// Independently pin the verifier's permitted signed diameter change. The post
// supplies twice the toolpath model's MAX_WEAR_RADIUS_MM to the same grammar.
const MAX_DIAMETER_MM: f64 = 0.2;

/// LinuxCNC's guard for a loaded tool, in the program's active length units.
/// Use the first physical line for a unique O-word label on every tool load.
/// The machine-unit scale comes from HALUI with HAL_PIN_VARS enabled.
/// An unavailable pin stops interpretation before the compensated lead.
pub fn wear_guard_blocks(
    tool: u32,
    first_line: usize,
    inches: bool,
    max_diameter_mm: f64,
) -> [String; 4] {
    let (limit, display_limit, unit) = if inches {
        (
            format!("[{max_diameter_mm} / 25.4]"),
            max_diameter_mm / MILLIMETERS_PER_INCH,
            "in",
        )
    } else {
        (max_diameter_mm.to_string(), max_diameter_mm, "mm")
    };
    // #5410 is in machine units. Normalize by the machine-unit limit first
    // so an entry exactly at either limit converts to exactly ±limit.
    let scale = "#<_hal[halui.machine.units-per-mm]>";
    let machine_limit = format!("[{max_diameter_mm} / [1 / {scale}]]");
    let label = format!("o<chipwise_wear_{first_line}>");
    [
        format!("{GUARD_PREFIX}[[#5410 / {machine_limit}] * {limit}]"),
        format!(
            "{label} if [[#5400 NE {tool}] OR [{scale} LE 0] OR [#<chipwise_wear> LT [0 - {limit}]] OR [#<chipwise_wear> GT {limit}]]"
        ),
        format!(
            "(ABORT, T{tool} D{tool} wear check: loaded T%d#5400 read %.9f#<chipwise_wear> {unit} allowed -{display_limit} to +{display_limit} {unit})"
        ),
        format!("{label} endif"),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(super) enum GuardState {
    Unloaded,
    NeedsCheck,
    Checked,
}

impl Interpreter<'_> {
    pub(super) fn check_wear_guard(
        &mut self,
        lines: &[&str],
        line: usize,
    ) -> Result<usize, (usize, Problem)> {
        let Some(tool) = self
            .tool
            .filter(|_| self.wear_guard == GuardState::NeedsCheck)
        else {
            return Err((
                line,
                invalid("Wear check requires a new M6 with a positive tool number"),
            ));
        };
        let guard = wear_guard_blocks(tool, line, self.inches, MAX_DIAMETER_MM);
        for (offset, expected) in guard.iter().enumerate() {
            if lines.get(offset).copied() != Some(expected.as_str()) {
                return Err((line + offset, invalid("Invalid LinuxCNC wear guard")));
            }
        }
        let diameter_mm = self
            .machine
            .wear_diameters_mm
            .get(&tool)
            .copied()
            .unwrap_or(0.0);
        let limit = MAX_DIAMETER_MM / self.scale();
        let diameter = (diameter_mm / MAX_DIAMETER_MM) * limit;
        if !(-limit..=limit).contains(&diameter) {
            let unit = if self.inches { "in" } else { "mm" };
            return Err((
                line + 2,
                invalid(format!(
                    "T{tool} D{tool} wear diameter {diameter} {unit} outside -{limit} to +{limit} {unit}"
                )),
            ));
        }
        self.wear_guard = GuardState::Checked;
        Ok(guard.len())
    }
}

#[derive(Clone, Copy)]
pub(super) struct Active {
    pub first: usize,
    pub left_radius: f64,
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    On {
        command: CutterCompensation,
        active: Active,
    },
    Off(Active),
}

pub(super) fn invalid(message: impl Into<String>) -> Problem {
    Problem::new("invalid_cutter_compensation", message)
}

type Xy = [f64; 2];

pub(super) fn xy_length(a: Xyz, b: Xyz) -> f64 {
    length(sub(xy(a), xy(b)))
}

/// Interpret the authored lead and offset its following nominal primitives.
/// Keep the programmed coordinates in the interpreter so modal, incremental,
/// and arc-centre words keep their meanings while the physical path shifts.
pub(super) fn offset_run(segments: &[Segment], radius: f64) -> Result<Vec<Segment>, Problem> {
    let (entry, rest) = segments
        .split_first()
        .expect("entry checked by interpreter");
    let (exit, cuts) = rest.split_last().expect("exit checked by interpreter");
    let mut adjusted = Vec::with_capacity(segments.len());

    let mut previous = OffsetMove::new(entry, radius)?;
    set_endpoint(&mut previous.segment, End::Start, xy(entry.start_work))?;
    for cut in cuts {
        let mut next = OffsetMove::new(cut, radius)?;
        let corner = join(&mut previous, &mut next, cut, radius)
            .map_err(|problem| problem.at(cut.line, cut.start_machine))?;
        adjusted.push(previous.segment);
        adjusted.extend(corner);
        previous = next;
    }

    let mut exit = exit.clone();
    set_endpoint(&mut exit, End::Start, xy(previous.segment.end_work))?;
    adjusted.extend([previous.segment, exit]);
    Ok(adjusted)
}

struct OffsetMove {
    segment: Segment,
    start_tangent: Xy,
    end_tangent: Xy,
}

impl OffsetMove {
    fn new(nominal: &Segment, radius: f64) -> Result<Self, Problem> {
        let start = xy(nominal.start_work);
        let end = xy(nominal.end_work);
        let (start_tangent, end_tangent) = if let Some(arc) = &nominal.arc {
            let center = xy(arc.center_work);
            let start_radial = sub(start, center);
            let end_radial = sub(end, center);
            let direction = arc.sweep_radians.signum();
            if length(start_radial).min(length(end_radial)) <= radius * direction {
                return Err(invalid(
                    "Concave arc radius must exceed the cutter compensation radius",
                )
                .at(nominal.line, nominal.start_machine));
            }
            (
                scale(left(unit(start_radial)), direction),
                scale(left(unit(end_radial)), direction),
            )
        } else {
            let tangent = unit(sub(end, start));
            (tangent, tangent)
        };
        let mut segment = nominal.clone();
        set_endpoint(
            &mut segment,
            End::Start,
            add(start, scale(left(start_tangent), radius)),
        )?;
        set_endpoint(
            &mut segment,
            End::Finish,
            add(end, scale(left(end_tangent), radius)),
        )?;
        Ok(Self {
            segment,
            start_tangent,
            end_tangent,
        })
    }
}

// LinuxCNC treats turns within 0.01 radians as tangent. For the remaining
// turns the exterior rolls around the programmed vertex. At an interior
// turn the adjacent offset primitives must intersect without reversal.
const TANGENT_ANGLE: f64 = 0.01;

fn join(
    previous: &mut OffsetMove,
    next: &mut OffsetMove,
    nominal: &Segment,
    radius: f64,
) -> Result<Option<Segment>, Problem> {
    let incoming = previous.end_tangent;
    let outgoing = next.start_tangent;
    let turn = angle(incoming, outgoing);
    let a = xy(previous.segment.end_work);
    let b = xy(next.segment.start_work);
    if turn.abs() <= TANGENT_ANGLE || a == b {
        set_endpoint(&mut next.segment, End::Start, a)?;
        refresh_arc(&mut next.segment)?;
        return Ok(None);
    }
    if turn.signum() != radius.signum() {
        let mut corner = next.segment.clone();
        corner.kind = if turn < 0.0 {
            SegmentKind::ArcCw
        } else {
            SegmentKind::ArcCcw
        };
        corner.start_work = previous.segment.end_work;
        corner.start_machine = previous.segment.end_machine;
        corner.end_work = next.segment.start_work;
        corner.end_machine = next.segment.start_machine;
        corner.compensation = None;
        corner.arc = Some(Arc {
            center_work: nominal.start_work,
            center_machine: nominal.start_machine,
            plane: Plane::Xy,
            turns: 1,
            sweep_radians: turn,
        });
        return Ok(Some(corner));
    }

    let vertex = xy(nominal.start_work);
    let [p, q] = [
        primitive(&previous.segment, End::Finish, incoming),
        primitive(&next.segment, End::Start, outgoing),
    ];
    let at = intersections(p, q)
        .into_iter()
        .flatten()
        .filter(|&point| {
            can_trim(&previous.segment, End::Finish, point, incoming)
                && can_trim(&next.segment, End::Start, point, outgoing)
        })
        .min_by(|&p, &q| length(sub(p, vertex)).total_cmp(&length(sub(q, vertex))))
        .ok_or_else(|| invalid("Adjacent profiles cannot fit the cutter compensation radius at this concave corner"))?;
    set_endpoint(&mut previous.segment, End::Finish, at)?;
    set_endpoint(&mut next.segment, End::Start, at)?;
    refresh_arc(&mut previous.segment)?;
    refresh_arc(&mut next.segment)?;
    Ok(None)
}

#[derive(Clone, Copy)]
enum End {
    Start,
    Finish,
}

impl End {
    fn point(self, segment: &Segment) -> Xyz {
        match self {
            Self::Start => segment.start_work,
            Self::Finish => segment.end_work,
        }
    }

    fn trim_sign(self) -> f64 {
        match self {
            Self::Start => 1.0,
            Self::Finish => -1.0,
        }
    }
}

fn can_trim(segment: &Segment, end: End, point: Xy, tangent: Xy) -> bool {
    let at = xy(end.point(segment));
    let trim_sign = end.trim_sign();
    let (amount, extent) = if let Some(arc) = &segment.arc {
        let center = xy(arc.center_work);
        (
            angle(sub(at, center), sub(point, center)) * arc.sweep_radians.signum() * trim_sign,
            arc.sweep_radians.abs(),
        )
    } else {
        (
            dot(sub(point, at), tangent) * trim_sign,
            dot(sub(xy(segment.end_work), xy(segment.start_work)), tangent),
        )
    };
    amount >= -1e-9 && amount < extent
}

fn set_endpoint(segment: &mut Segment, end: End, point: Xy) -> Result<(), Problem> {
    let (work, machine) = match end {
        End::Start => (&mut segment.start_work, &mut segment.start_machine),
        End::Finish => (&mut segment.end_work, &mut segment.end_machine),
    };
    let delta = sub(point, xy(*work));
    *work = finite_point([point[0], point[1], work[2]])?;
    *machine = finite_point([machine[0] + delta[0], machine[1] + delta[1], machine[2]])?;
    Ok(())
}

fn refresh_arc(segment: &mut Segment) -> Result<(), Problem> {
    if let Some(arc) = &mut segment.arc {
        let path = ArcPath::new(
            segment.start_work,
            segment.end_work,
            arc.center_work,
            arc.plane,
            segment.kind == SegmentKind::ArcCw,
            arc.turns,
        )
        .ok_or_else(|| invalid("Compensated arc is degenerate"))?;
        let delta = path.sweep - arc.sweep_radians;
        // If trimming crosses a complete turn boundary, the angular range
        // computed from the previous P count can wrap by one revolution.
        arc.sweep_radians = path.sweep - (delta / TAU).round() * TAU;
        arc.turns = (arc.sweep_radians.abs() / TAU).ceil().max(1.0) as u32;
        if arc.sweep_radians.signum() != path.sweep.signum() || arc.sweep_radians == 0.0 {
            return Err(invalid("Compensated arc would reverse or collapse"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Primitive {
    Line { through: Xy, unit: Xy },
    Arc { center: Xy, radius: f64 },
}

fn primitive(segment: &Segment, end: End, tangent: Xy) -> Primitive {
    let through = xy(end.point(segment));
    if let Some(arc) = &segment.arc {
        let center = xy(arc.center_work);
        Primitive::Arc {
            center,
            radius: length(sub(through, center)),
        }
    } else {
        Primitive::Line {
            through,
            unit: tangent,
        }
    }
}

fn intersections(a: Primitive, b: Primitive) -> [Option<Xy>; 2] {
    use Primitive::{Arc, Line};
    match (a, b) {
        (
            Line {
                through: p,
                unit: u,
            },
            Line {
                through: q,
                unit: v,
            },
        ) => {
            let det = cross(u, v);
            if det.abs() <= 1e-12 {
                [None, None]
            } else {
                [Some(add(p, scale(u, cross(sub(q, p), v) / det))), None]
            }
        }
        (Line { through, unit }, Arc { center, radius })
        | (Arc { center, radius }, Line { through, unit }) => {
            line_circle(through, unit, center, radius)
        }
        (
            Arc {
                center: p,
                radius: r,
            },
            Arc {
                center: q,
                radius: s,
            },
        ) => {
            let delta = sub(q, p);
            let separation = length(delta);
            if separation == 0.0 {
                return [None, None];
            }
            let normal = scale(delta, 1.0 / separation);
            let chord = (separation + (r - s) * (r + s) / separation) / 2.0;
            line_circle(add(p, scale(normal, chord)), left(normal), p, r)
        }
    }
}

fn line_circle(through: Xy, unit: Xy, center: Xy, radius: f64) -> [Option<Xy>; 2] {
    let closest = add(through, scale(unit, dot(sub(center, through), unit)));
    let height = length(sub(center, closest));
    if height > radius {
        return [None, None];
    }
    let half = ((radius - height) * (radius + height)).sqrt();
    [
        Some(add(closest, scale(unit, -half))),
        Some(add(closest, scale(unit, half))),
    ]
}

fn xy(point: Xyz) -> Xy {
    [point[0], point[1]]
}
fn add(a: Xy, b: Xy) -> Xy {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: Xy, b: Xy) -> Xy {
    [a[0] - b[0], a[1] - b[1]]
}
fn scale(a: Xy, factor: f64) -> Xy {
    [a[0] * factor, a[1] * factor]
}
fn left(a: Xy) -> Xy {
    [-a[1], a[0]]
}
fn dot(a: Xy, b: Xy) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: Xy, b: Xy) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn length(a: Xy) -> f64 {
    chipwise_trig::hypot(a[0], a[1])
}
fn unit(a: Xy) -> Xy {
    let norm = length(a);
    [a[0] / norm, a[1] / norm]
}
fn angle(a: Xy, b: Xy) -> f64 {
    chipwise_trig::atan2(cross(a, b), dot(a, b))
}
