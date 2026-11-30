//! Policy requests and nearest-direction projection in the part frame.

use std::f64::consts::{PI, TAU};

use chipwise_cutter::Cutter;
use chipwise_geom::{Point2, Point3, Unit3, tolerance::ToleranceBudget};

/// A guide location at which an axis policy is evaluated.
#[derive(Debug, Clone, Copy)]
pub struct PassPoint {
    /// Guide location in the part frame.
    pub guide: Point3,
    /// Chart coordinates, when a chart supplies the guide.
    pub chart_point: Option<Point2>,
    /// Chart nominal direction at the guide.
    pub chart_normal: Unit3,
    /// Directed unit tangent along the guide. At a sharp corner each
    /// side supplies its one-sided tangent.
    pub feed_direction: Unit3,
    /// Outward surface normal from an earlier contact solve, when available.
    pub contact_normal: Option<Unit3>,
}

/// Immutable inputs available to a policy.
pub struct AxisCtx<'a> {
    /// Cutter whose axis is being planned.
    pub cutter: &'a Cutter,
    /// Planning tolerance in millimetres.
    pub tolerance: &'a ToleranceBudget,
}

/// Whether the policy permits a material change of axis before solving contact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisFreedom {
    /// A projected direction is acceptable. Contact uses that new direction.
    Flexible,
    /// Projection must stay within the linear orientation allowance at reach.
    Exact,
}

/// Role of a request in axis precedence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum AxisPriority {
    /// The primary operation policy.
    #[default]
    Primary,
    /// A request made while avoiding collisions.
    CollisionAvoidance,
    /// The final constraint from the machine profile.
    MachineLimits,
}

/// Desired tool direction and how it may be adjusted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisRequest {
    /// Unit direction toward the spindle.
    pub desired: Unit3,
    /// Permitted departure from the requested direction.
    pub freedom: AxisFreedom,
    /// Precedence role, available to the policy composition stage.
    pub priority: AxisPriority,
}

impl AxisRequest {
    /// Create a primary request.
    pub const fn new(desired: Unit3, freedom: AxisFreedom) -> Self {
        Self {
            desired,
            freedom,
            priority: AxisPriority::Primary,
        }
    }
}

/// Part-frame tool-axis policy, usable behind a shared trait object.
pub trait AxisPolicy: Send + Sync {
    /// Request the axis at a guide point.
    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest;
}

/// A constant, exact tool axis.
#[derive(Debug, Clone, Copy)]
pub struct Fixed(pub Unit3);

impl AxisPolicy for Fixed {
    fn axis(&self, _: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(self.0, AxisFreedom::Exact)
    }
}

/// The chart's outward direction, with machine projection allowed.
#[derive(Debug, Clone, Copy, Default)]
pub struct ChartNormal;

impl AxisPolicy for ChartNormal {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(at.chart_normal, AxisFreedom::Flexible)
    }
}

/// Nearest feasible direction and its smaller angular distance from the request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projection {
    /// The projected unit axis. When there is no feasible direction this is the request.
    pub axis: Unit3,
    /// Absolute error in radians, or positive infinity for an empty or invalid set.
    pub error_rad: f64,
}

/// Reachable part-frame tool-axis directions, independent of machine lowering.
pub trait AdmissibleAxes: Send + Sync {
    /// Project onto the nearest reachable axis. Empty sets report infinite error.
    fn project(&self, desired: Unit3) -> Projection;
    /// Whether the direction is reachable within the given angular tolerance in radians.
    fn contains(&self, axis: Unit3, tol: f64) -> bool {
        tol.is_finite() && tol >= 0.0 && self.project(axis).error_rad <= tol
    }
}

/// Standard admissible sets. The machine owner can provide an equivalent
/// profile type and CAM can adapt it to [AdmissibleAxes] at the integration boundary.
#[derive(Debug, Clone, PartialEq)]
pub enum Admissible {
    /// All unit directions.
    All,
    /// One direction.
    Single(Unit3),
    /// All unit directions perpendicular to the given normal.
    GreatCircle {
        /// Unit normal of the plane of feasible axes.
        normal: Unit3,
    },
    /// Closed spherical band with an optional directed azimuth window.
    Cone {
        /// Unit pole for the tilt and azimuth coordinates.
        axis: Unit3,
        /// Inclusive minimum tilt in `[0, π]`.
        min_tilt: f64,
        /// Inclusive maximum tilt in `[min_tilt, π]`.
        max_tilt: f64,
        /// Zero-azimuth reference and inclusive angle limits in radians,
        /// increasing with positive rotation about the pole. Use an unwrapped
        /// interval of width at most one turn. The reference is projected
        /// onto the pole's equator. Pole directions have no azimuth constraint.
        azimuth: Option<(Unit3, f64, f64)>,
    },
    /// Union of sets. Equal minima select the first member in input order.
    Union(Vec<Admissible>),
}

impl AdmissibleAxes for Admissible {
    fn project(&self, desired: Unit3) -> Projection {
        let projected = match self {
            Self::All => Some(desired),
            Self::Single(axis) => Some(*axis),
            Self::GreatCircle { normal } => {
                // A pole has infinitely many minimizers. Use the first
                // vector in the normal's deterministic orthonormal pair.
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
                return sets.iter().map(|set| set.project(desired)).fold(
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
                );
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
}

fn cone_projection(
    desired: Unit3,
    pole: Unit3,
    min_tilt: f64,
    max_tilt: f64,
    azimuth: Option<(Unit3, f64, f64)>,
) -> Option<Unit3> {
    if !(0.0 <= min_tilt && min_tilt <= max_tilt && max_tilt <= PI) {
        return None;
    }
    let pole_vec = pole.get().normalize();
    let equator = if desired == pole || desired == -pole {
        chipwise_geom::Vec3::ZERO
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
        let direction = |angle: f64| x * angle.cos() + y * angle.sin();
        let start = min.rem_euclid(TAU);
        let end = start + width;
        if let Some(nearest) = normalized(equator) {
            let preferred = equator.dot(y).atan2(equator.dot(x));
            if (preferred - start).rem_euclid(TAU) <= width {
                nearest.get()
            } else if direction(end).dot(equator) > direction(start).dot(equator) {
                direction(end)
            } else {
                direction(start)
            }
        } else {
            // At a pole use the lower azimuth bound.
            direction(start)
        }
    } else {
        normalized(equator)
            .unwrap_or_else(|| pole.any_orthonormal_pair().0)
            .get()
    };

    // For every tilt in [0, π], sin(tilt) is nonnegative. The chosen
    // azimuth therefore maximizes the dot product at every possible tilt.
    let axial = desired.get().dot(pole_vec);
    let transverse = desired.get().dot(radial);
    let dot = |t: f64| axial * t.cos() + transverse * t.sin();
    let stationary = transverse.atan2(axial);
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
        Unit3::new(pole_vec * tilt.cos() + radial * tilt.sin())
    }
}

fn normalized(vector: chipwise_geom::Vec3) -> Option<Unit3> {
    Unit3::new(vector / vector.abs().max_element())
}
