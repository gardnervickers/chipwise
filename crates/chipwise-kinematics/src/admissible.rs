//! Part-frame orientation sets and nearest-direction projection.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::f64::consts::{PI, TAU};

use chipwise_geom::{Unit3, Vec3};
use chipwise_tools::RotarySide;
use serde::{Deserialize, Serialize};

use crate::{
    Frame, MachineModel, Pose, RotaryProfile, RotaryTravel, Setup,
    profile::{part_direction, zero_spindle},
    rotate,
};

/// A reference direction and inclusive minimum and maximum azimuth in radians.
///
/// The reference is projected onto the pole's equator. Positive angles follow
/// the right-hand rule about the pole. The interval is unwrapped and at most
/// one turn wide. Both poles have undefined azimuth and meet every window.
pub type AzimuthRange = (Unit3, f64, f64);

/// Nearest reachable direction and the smaller angular distance to it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Projection {
    /// Nearest direction, or the request itself for an empty or invalid set.
    pub axis: Unit3,
    /// Absolute error in radians, or positive infinity for an empty or invalid set.
    /// The unbounded error is serialized as an absent value (JSON `null`).
    #[serde(with = "angular_distance")]
    pub error_rad: f64,
}

mod angular_distance {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        (*value != f64::INFINITY)
            .then_some(*value)
            .serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
        Ok(Option::deserialize(deserializer)?.unwrap_or(f64::INFINITY))
    }
}

/// Standard sets of part-frame tool directions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Admissible {
    /// All unit directions.
    All,
    /// One direction.
    Single(Unit3),
    /// All unit directions perpendicular to the given normal.
    GreatCircle {
        /// Normal to the plane of feasible axes.
        normal: Unit3,
    },
    /// Closed spherical band. Equal tilts describe a circle of latitude.
    Cone {
        /// Pole for the tilt and azimuth coordinates.
        axis: Unit3,
        /// Inclusive minimum tilt in `[0, π]`.
        min_tilt: f64,
        /// Inclusive maximum tilt in `[min_tilt, π]`.
        max_tilt: f64,
        /// Optional right-handed azimuth window.
        azimuth: Option<AzimuthRange>,
    },
    /// Union of sets, with equal minima resolved in input order.
    Union(Vec<Admissible>),
}

impl Admissible {
    /// Project onto the nearest direction.
    ///
    /// At a pole use the first of [Unit3::any_orthonormal_pair] for a full
    /// band or great circle, and the lower azimuth for a restricted band.
    /// This matches camcore's axis-policy projection contract.
    pub fn project(&self, desired: Unit3) -> Projection {
        let projected = match self {
            Self::All => Some(desired),
            Self::Single(axis) => Some(*axis),
            Self::GreatCircle { normal } => {
                let v = normal.get().cross(desired.get()).cross(normal.get());
                Some(normalized(v).unwrap_or_else(|| normal.any_orthonormal_pair().0))
            }
            Self::Cone {
                axis,
                min_tilt,
                max_tilt,
                azimuth,
            } => cone_projection(desired, *axis, *min_tilt, *max_tilt, *azimuth),
            Self::Union(sets) => {
                return nearest(sets.iter(), desired);
            }
        };
        projected.map_or(
            Projection {
                axis: desired,
                error_rad: f64::INFINITY,
            },
            |axis| Projection {
                axis,
                error_rad: desired.angle_to(&axis),
            },
        )
    }

    /// Whether the direction is reachable within a nonnegative angular tolerance.
    pub fn contains(&self, axis: Unit3, tol_rad: f64) -> bool {
        tol_rad.is_finite() && tol_rad >= 0.0 && self.project(axis).error_rad <= tol_rad
    }

    /// Build the orientation set for a part mounting.
    ///
    /// This form is exact for a single rotary stage, a full outer turn, and
    /// paired chains whose inner stage traces a meridian about the outer
    /// stage. Those cases cover all bundled profiles. With a limited outer
    /// stage and a nonmeridional inner sweep, the spherical boundary can be
    /// curved in tilt–azimuth coordinates. In that case this form describes
    /// a containing latitude band. Use [Self::project_for_machine] for an
    /// exact nearest-axis query in that case.
    pub fn for_machine(profile: &MachineModel, setup: &Setup) -> Self {
        match MachineSet::new(profile, setup) {
            MachineSet::Sectors(sectors) => sectors,
            MachineSet::General {
                spindle,
                inner,
                outer,
            } => latitude_band(spindle, inner, outer.direction),
        }
    }

    /// Exact nearest direction for any configured chain and mounting.
    ///
    /// Uses inverse kinematics to recognize the reachable interior when the
    /// machine's set has a nonmeridional boundary. For exterior requests the
    /// nearest direction lies on a travel edge or a singular sweep. Equal
    /// minima prefer fixed inner angles, then fixed outer angles, then
    /// singular sweeps, in increasing phase order within each sweep family.
    pub fn project_for_machine(
        profile: &MachineModel,
        setup: &Setup,
        desired: Unit3,
    ) -> Projection {
        match MachineSet::new(profile, setup) {
            MachineSet::Sectors(sectors) => sectors.project(desired),
            MachineSet::General {
                spindle,
                inner,
                outer,
            } => {
                let requested = Pose {
                    tip: [0.0; 3],
                    axis: desired.get().to_array(),
                };
                if profile
                    .inverse(setup, requested, [0.0; 6], 0.0)
                    .is_ok_and(|solutions| !solutions.is_empty())
                {
                    return Projection {
                        axis: desired,
                        error_rad: 0.0,
                    };
                }
                project_boundary(spindle, inner, outer, desired)
            }
        }
    }
}

fn nearest<'a>(sets: impl Iterator<Item = &'a Admissible>, desired: Unit3) -> Projection {
    sets.map(|set| set.project(desired)).fold(
        Projection {
            axis: desired,
            error_rad: f64::INFINITY,
        },
        |best, next| {
            if next.error_rad < best.error_rad {
                next
            } else {
                best
            }
        },
    )
}

fn cone_projection(
    desired: Unit3,
    pole: Unit3,
    min_tilt: f64,
    max_tilt: f64,
    azimuth: Option<AzimuthRange>,
) -> Option<Unit3> {
    if !(0.0 <= min_tilt && min_tilt <= max_tilt && max_tilt <= PI) {
        return None;
    }
    let pole_vec = pole.get().normalize();
    let equator = if desired == pole || desired == -pole {
        Vec3::ZERO
    } else {
        pole_vec.cross(desired.get()).cross(pole_vec)
    };
    let radial = if let Some((reference, min, max)) = azimuth {
        let width = max - min;
        if !(0.0..=TAU).contains(&width) {
            return None;
        }
        let x = Unit3::new(pole_vec.cross(reference.get()).cross(pole_vec))?.get();
        let y = pole_vec.cross(x);
        let direction = |angle: f64| x * chipwise_trig::cos(angle) + y * chipwise_trig::sin(angle);
        let start = min.rem_euclid(TAU);
        let end = start + width;
        if let Some(nearest) = normalized(equator) {
            let preferred = chipwise_trig::atan2(equator.dot(y), equator.dot(x));
            if (preferred - start).rem_euclid(TAU) <= width {
                nearest.get()
            } else if direction(end).dot(equator) > direction(start).dot(equator) {
                direction(end)
            } else {
                direction(start)
            }
        } else {
            direction(start)
        }
    } else {
        normalized(equator)
            .unwrap_or_else(|| pole.any_orthonormal_pair().0)
            .get()
    };

    // Since sin(tilt) is nonnegative, the chosen azimuth maximizes the
    // desired-axis dot product at every possible tilt.
    let axial = desired.get().dot(pole_vec);
    let transverse = desired.get().dot(radial);
    let dot = |t: f64| axial * chipwise_trig::cos(t) + transverse * chipwise_trig::sin(t);
    let stationary = chipwise_trig::atan2(transverse, axial);
    let tilt = if (min_tilt..=max_tilt).contains(&stationary) {
        stationary
    } else if dot(max_tilt) > dot(min_tilt) {
        max_tilt
    } else {
        min_tilt
    };
    if tilt == 0.0 {
        Some(pole)
    } else if tilt == PI {
        Some(-pole)
    } else {
        Unit3::new(pole_vec * chipwise_trig::cos(tilt) + radial * chipwise_trig::sin(tilt))
    }
}

fn normalized(vector: Vec3) -> Option<Unit3> {
    Unit3::new(vector / vector.abs().max_element())
}

// Roundoff guard for geometric identities after a rigid mounting transform.
const AXIS_EPS: f64 = 32.0 * f64::EPSILON;

#[derive(Clone, Copy)]
struct Angles {
    start: f64,
    width: f64,
}

impl Angles {
    fn from_travel(travel: RotaryTravel, factor: f64) -> Self {
        match travel {
            RotaryTravel::Continuous => Self {
                start: 0.0,
                width: TAU,
            },
            RotaryTravel::Limited { min, max } => Self {
                start: (if factor > 0.0 { min } else { -max })
                    .rem_euclid(360.0)
                    .to_radians(),
                width: ((max - min).min(360.0)).to_radians(),
            },
        }
    }

    fn end(self) -> f64 {
        self.start + self.width
    }

    fn full(self) -> bool {
        self.width >= TAU
    }

    fn fixed(self) -> bool {
        self.end() == self.start
    }

    fn azimuth(self, reference: Unit3) -> Option<AzimuthRange> {
        if self.full() {
            None
        } else {
            // Choose a small-magnitude representative so start + width keeps
            // its precision. Clamp only a roundoff overshoot at one full turn.
            let start = if self.start > PI {
                self.start - TAU
            } else {
                self.start
            };
            Some((reference, start, (start + self.width).min(start + TAU)))
        }
    }

    fn contains(self, angle: f64) -> bool {
        self.full() || (angle - self.start).rem_euclid(TAU) <= self.width
    }
}

#[derive(Clone, Copy)]
struct Stage {
    direction: Unit3,
    travel: Angles,
}

impl Stage {
    fn new(rotary: &RotaryProfile, setup: &Setup) -> Self {
        let side_sign = if rotary.side == RotarySide::Table {
            -1.0
        } else {
            1.0
        };
        Self {
            direction: part_direction(setup.work_from_part, rotary.direction),
            travel: Angles::from_travel(rotary.travel, side_sign * rotary.sign),
        }
    }
}

enum MachineSet {
    Sectors(Admissible),
    General {
        spindle: Unit3,
        inner: Stage,
        outer: Stage,
    },
}

impl MachineSet {
    fn new(profile: &MachineModel, setup: &Setup) -> Self {
        if Frame::new(setup.work_from_part).is_err() {
            return Self::Sectors(Admissible::Union(Vec::new()));
        }
        let mut stages = profile
            .orientation_stages()
            .map(|rotary| Stage::new(rotary, setup));
        let spindle = part_direction(setup.work_from_part, zero_spindle());
        match (stages.next(), stages.next()) {
            (None, _) => Self::Sectors(Admissible::Single(spindle)),
            (Some(stage), None) => Self::Sectors(circle(spindle, stage.direction, stage.travel)),
            (Some(inner), Some(outer)) => paired(spindle, inner, outer),
        }
    }
}

fn turned(point: Unit3, axis: Unit3, angle: f64) -> Unit3 {
    Unit3::new(Vec3::from_array(rotate(
        point.get().to_array(),
        axis.get().to_array(),
        angle,
    )))
    .unwrap_or(point)
}

fn band(axis: Unit3, min_tilt: f64, max_tilt: f64, azimuth: Option<AzimuthRange>) -> Admissible {
    Admissible::Cone {
        axis,
        min_tilt,
        max_tilt,
        azimuth,
    }
}

fn circle(spindle: Unit3, pole: Unit3, travel: Angles) -> Admissible {
    let perpendicular = pole.get().cross(spindle.get());
    if perpendicular.length() <= AXIS_EPS || travel.fixed() {
        return Admissible::Single(turned(spindle, pole, travel.start));
    }
    let tilt = spindle.angle_to(&pole);
    if travel.full() && spindle.get().dot(pole.get()).abs() <= AXIS_EPS {
        Admissible::GreatCircle { normal: pole }
    } else {
        band(pole, tilt, tilt, travel.azimuth(spindle))
    }
}

fn paired(spindle: Unit3, inner: Stage, outer: Stage) -> MachineSet {
    let a = inner.direction;
    let b = outer.direction;
    let same_axis = a.get().dot(b.get());
    if a.get().cross(b.get()).length() <= AXIS_EPS {
        let inner_start = if same_axis < 0.0 {
            -inner.travel.end()
        } else {
            inner.travel.start
        };
        return MachineSet::Sectors(circle(
            spindle,
            b,
            Angles {
                start: (inner_start + outer.travel.start).rem_euclid(TAU),
                width: (inner.travel.width + outer.travel.width).min(TAU),
            },
        ));
    }
    if inner.travel.fixed() || a.get().cross(spindle.get()).length() <= AXIS_EPS {
        return MachineSet::Sectors(circle(
            turned(spindle, a, inner.travel.start),
            b,
            outer.travel,
        ));
    }
    if outer.travel.fixed() {
        return MachineSet::Sectors(circle(
            turned(spindle, b, outer.travel.start),
            turned(a, b, outer.travel.start),
            inner.travel,
        ));
    }
    if a.get().dot(b.get()).abs() <= AXIS_EPS && a.get().dot(spindle.get()).abs() <= AXIS_EPS {
        return MachineSet::Sectors(meridian(spindle, inner, outer));
    }
    if outer.travel.full() {
        return MachineSet::Sectors(latitude_band(spindle, inner, b));
    }
    MachineSet::General {
        spindle,
        inner,
        outer,
    }
}

fn critical_phases(spindle: Unit3, inner: Stage, pole: Unit3) -> impl Iterator<Item = f64> {
    // The axial projection is c + d cos(angle) + e sin(angle). Its only
    // stationary phases are atan2(e, d) and the opposite phase.
    let a = inner.direction.get();
    let b = pole.get();
    let s = spindle.get();
    let phase = chipwise_trig::atan2(b.dot(a.cross(s)), b.dot(s - a * a.dot(s)));
    let travel = inner.travel;
    let mut critical =
        [phase, phase + PI].map(|angle| (angle - travel.start).rem_euclid(TAU) + travel.start);
    critical.sort_by(f64::total_cmp);
    critical
        .into_iter()
        .filter(move |&angle| travel.contains(angle))
}

fn latitude_band(spindle: Unit3, inner: Stage, pole: Unit3) -> Admissible {
    let start = inner.travel.start;
    let end = inner.travel.end();
    let tilt = |angle| turned(spindle, inner.direction, angle).angle_to(&pole);
    let mut lo = tilt(start).min(tilt(end));
    let mut hi = tilt(start).max(tilt(end));
    for angle in critical_phases(spindle, inner, pole) {
        let value = tilt(angle);
        lo = lo.min(value);
        hi = hi.max(value);
    }
    band(pole, lo, hi, None)
}

fn project_boundary(spindle: Unit3, inner: Stage, outer: Stage, desired: Unit3) -> Projection {
    let sweep_outer = |angle| {
        circle(
            turned(spindle, inner.direction, angle),
            outer.direction,
            outer.travel,
        )
    };
    let sweep_inner = |angle| {
        circle(
            turned(spindle, outer.direction, angle),
            turned(inner.direction, outer.direction, angle),
            inner.travel,
        )
    };
    let mut edges = Vec::with_capacity(6);
    if !inner.travel.full() {
        edges.extend([inner.travel.start, inner.travel.end()].map(sweep_outer));
    }
    edges.extend([outer.travel.start, outer.travel.end()].map(sweep_inner));
    // Away from these phases the parameter map has full rank, so its
    // interior is open in the sphere. A nearest point for an exterior
    // request cannot lie in that interior.
    edges.extend(critical_phases(spindle, inner, outer.direction).map(sweep_outer));
    nearest(edges.iter(), desired)
}

fn meridian(spindle: Unit3, inner: Stage, outer: Stage) -> Admissible {
    let a = inner.direction.get();
    let b = outer.direction.get();
    let s = spindle.get();
    let phase = chipwise_trig::atan2(a.dot(b.cross(s)), b.dot(s));
    let start = (inner.travel.start + phase).rem_euclid(TAU);
    let end = start + inner.travel.width;
    let radial = Unit3::new(a.cross(b)).unwrap_or_else(|| outer.direction.any_orthonormal_pair().0);
    // Each half turn has one azimuth at zero swivel, with tilt monotonic
    // from pole to pole. Crossings contribute both meridians, which differ
    // by π even if the mechanical swivel's limited window is asymmetric.
    let mut sets = Vec::new();
    for half_turn in 0..4 {
        let base = f64::from(half_turn) * PI;
        let lo = start.max(base);
        let hi = end.min(base + PI);
        if lo < hi {
            let (min, max, reference) = if half_turn % 2 == 0 {
                (lo - base, hi - base, radial)
            } else {
                (base + PI - hi, base + PI - lo, -radial)
            };
            sets.push(band(
                outer.direction,
                min,
                max,
                outer.travel.azimuth(reference),
            ));
        }
    }
    if outer.travel.full() {
        // The tilt image of a connected interval is connected, even when
        // intermediate meridians change sign.
        latitude_band(spindle, inner, outer.direction)
    } else if sets.len() == 1 {
        sets.remove(0)
    } else {
        Admissible::Union(sets)
    }
}
