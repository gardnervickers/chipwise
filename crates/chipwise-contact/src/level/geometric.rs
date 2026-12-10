//! Certified contact fibres on arbitrary geometric charts.

use chipwise_geom::{
    Aabb2, ChartGeometry, ChartPoint, GeomError, Point2, Point3, Unit3, Vec2, Vec3,
};
use rayon::prelude::*;

use super::fibres::insert;
use super::{Fibre, FibreDirection, LevelChart, LevelContact, finite_error};
use crate::{ContactError, LocateQuery, ToolPose};

const MAX_FIBRE_WORK: usize = 16_384;

/// Tool axis over the lifted chart.
#[derive(Clone, Copy)]
pub enum AxisField<'a> {
    /// One fixed part-frame axis.
    Constant(Unit3),
    /// A policy-driven field with a certified angular Lipschitz bound.
    Varying {
        /// Evaluate the part-frame tool axis from chart coordinates and their lift.
        axis: &'a (dyn Fn(Point2, ChartPoint) -> Result<Unit3, GeomError> + Sync),
        /// Maximum angular change in radians per unit change of the varying
        /// coordinate, holding the other fixed. This must bound every queried
        /// interval, including across a periodic seam.
        max_angular_rate: f64,
    },
}

impl AxisField<'_> {
    fn at(self, q: Point2, lifted: ChartPoint) -> Result<Unit3, GeomError> {
        match self {
            Self::Constant(axis) => Ok(axis),
            Self::Varying { axis, .. } => axis(q, lifted),
        }
    }

    fn angular_rate(self) -> f64 {
        match self {
            Self::Constant(_) => 0.0,
            Self::Varying {
                max_angular_rate, ..
            } => max_angular_rate,
        }
    }
}

/// Retained-part queries on a geometric chart at a fixed depth.
///
/// The chart supplies a certified lift speed bound for each queried fibre.
/// Fibres without that bound and spans without a clearance certificate are
/// reported as unresolved. A lift chord bound also supports loop extraction.
pub struct ChartLevel<'c, 'm> {
    contact: &'c LevelContact<'m>,
    chart: &'c dyn ChartGeometry,
    depth: f64,
    axis: AxisField<'c>,
    metric_stretch: Option<f64>,
}

impl<'c, 'm> ChartLevel<'c, 'm> {
    /// Adapt a geometric chart and tool-axis field to the contact level API.
    pub fn new(
        contact: &'c LevelContact<'m>,
        chart: &'c dyn ChartGeometry,
        depth: f64,
        axis: AxisField<'c>,
    ) -> Self {
        Self {
            contact,
            chart,
            depth,
            axis,
            metric_stretch: None,
        }
    }

    /// Supply a certified upper bound on metric stretch throughout the
    /// domain used for loop extraction. Uniform metrics can supply this
    /// bound automatically. A fibre query needs only the lift speed along
    /// its own interval.
    pub fn with_metric_stretch(mut self, stretch: f64) -> Self {
        self.metric_stretch = Some(stretch);
        self
    }

    fn boundary_guard(&self) -> f64 {
        let tolerance = self.contact.numerical_tolerance();
        if self.axis.angular_rate() > 0.0 {
            tolerance.max(self.contact.contact_share * 0.01)
        } else {
            tolerance
        }
    }

    /// Query one closed range in continuous chart coordinates.
    pub fn fibre(
        &self,
        direction: FibreDirection,
        fixed: f64,
        limits: [f64; 2],
    ) -> Result<Fibre, ContactError> {
        if !fixed.is_finite() || !self.depth.is_finite() {
            return Err(finite_error("Chart fibre fixed coordinate and depth", None));
        }
        LocateQuery::new(Point3::ZERO, Vec3::Z, Vec3::X, limits[0], limits[1])?;
        let rate = self.axis.angular_rate();
        if !rate.is_finite() || rate < 0.0 {
            return Err(ContactError::InvalidGrid {
                location: Point3::ZERO,
                what: "Chart axis field requires a finite nonnegative angular rate",
            });
        }
        let point = |parameter| match direction {
            FibreDirection::X => Point2::new(parameter, fixed),
            FibreDirection::Y => Point2::new(fixed, parameter),
        };
        let [start, end] = limits;
        if start == end {
            return match self.blocked(point(start)) {
                Ok(true) => Ok(Fibre {
                    blocked: vec![limits],
                    unresolved: vec![],
                }),
                Ok(false) => Ok(Fibre::default()),
                Err(ContactError::Precision { .. }) => Ok(Fibre {
                    blocked: vec![],
                    unresolved: vec![limits],
                }),
                Err(error) => Err(error),
            };
        }

        let Some(tip_speed) = self
            .chart
            .lift_speed_bound(point(start), point(end), self.depth)?
        else {
            return Ok(Fibre {
                blocked: vec![],
                unresolved: vec![limits],
            });
        };
        if !tip_speed.is_finite() || tip_speed < 0.0 {
            return Err(ContactError::InvalidGrid {
                location: self.pose(point(start))?.tip,
                what: "Chart fibre requires a finite nonnegative lift speed bound",
            });
        }
        let tool_extent = chipwise_trig::hypot(
            self.contact.radius,
            self.contact.z[0].abs().max(self.contact.z[1].abs()),
        );
        let width = end - start;
        let min_width = self.contact.numerical_tolerance() / 1024.0;
        let mut work = 0;
        let mut result = Fibre::default();
        let mut stack = vec![limits];

        while let Some(span @ [low, high]) = stack.pop() {
            if work == MAX_FIBRE_WORK {
                insert(&mut result.unresolved, span);
                continue;
            }
            work += 1;
            let mid = low.midpoint(high);
            let half = (high - mid).max(mid - low);
            let pose = self.pose(point(mid))?;
            let travel = tip_speed * (half / width);
            // The cutter is axisymmetric. Match its points by the minimum
            // rotation taking the midpoint axis to the current axis. Every
            // point stays within tip travel plus tool_extent * angle; the
            // rotation angle is bounded by rate times parameter travel.
            let rotation = (rate * half).min(std::f64::consts::PI) * tool_extent;
            let pad = 128.0
                * f64::EPSILON
                * (1.0 + pose.tip.abs().max_element() + tool_extent + travel + rotation);
            let reach = travel + rotation + pad;
            if !reach.is_finite() {
                insert(&mut result.unresolved, span);
                continue;
            }

            // These radii certify pose clearance or penetration throughout
            // the full displacement ball. For open meshes the distance
            // query also bounds winding changes at its material probe.
            // No sampled point classification implies a free neighbourhood.
            let query_tolerance = (reach * 0.125).clamp(self.contact.tolerance * 0.0001, 0.02);
            let distance = self.contact.distance(pose, query_tolerance, 0.0, reach)?;
            if distance.free_radius >= reach {
                continue;
            }
            if distance.blocked_radius > reach {
                insert(&mut result.blocked, span);
            } else if high - low > min_width && low < mid && mid < high {
                stack.push([mid, high]);
                stack.push([low, mid]);
            } else {
                insert(&mut result.unresolved, span);
            }
        }
        // Match the endpoint guard of the analytic solvers. A point close
        // to an unknown transition can lie in an analytic blocked bracket
        // even when it is individually clear. Keep that much of the
        // neighbouring clear span out of the free set as well.
        let guard = self.boundary_guard();
        for [low, high] in std::mem::take(&mut result.unresolved) {
            let next = result.blocked.partition_point(|span| span[0] < high);
            let lower = result.blocked[..next].last().map_or(start, |span| span[1]);
            let upper = result.blocked.get(next).map_or(end, |span| span[0]);
            insert(
                &mut result.unresolved,
                [(low - guard).max(lower), (high + guard).min(upper)],
            );
        }
        Ok(result)
    }
}

impl LevelChart for ChartLevel<'_, '_> {
    fn period(&self) -> Option<f64> {
        self.periods().map(|period| period.y).filter(|&p| p != 0.0)
    }

    fn periods(&self) -> Option<Vec2> {
        self.chart.period()
    }

    fn metric_stretch(&self, cell: Aabb2) -> Option<f64> {
        if self.metric_stretch.is_some() {
            return self.metric_stretch;
        }
        if !self.chart.uniform_metric() {
            return None;
        }
        let metric = self.chart.metric(cell.min, self.depth).ok()?;
        // The maximum absolute row sum bounds the largest eigenvalue.
        Some((metric.uu.max(metric.vv) + metric.uv.abs()).sqrt().max(1.0))
    }

    fn numerical_tolerance(&self) -> f64 {
        // Reserve room for both the boundary guard and refinement.
        2.0 * self.boundary_guard()
    }

    fn pose(&self, point: Point2) -> Result<ToolPose, ContactError> {
        let lifted = self.chart.lift(point, self.depth)?;
        if !lifted.point.is_finite() {
            return Err(finite_error("Chart tip", None));
        }
        Ok(ToolPose {
            tip: lifted.point,
            axis: self.axis.at(point, lifted)?,
        })
    }

    fn lift_chord_deviation(&self, from: Point2, to: Point2) -> f64 {
        self.chart
            .lift_chord_deviation(from, to, self.depth)
            .ok()
            .flatten()
            .filter(|&bound| bound >= 0.0)
            .unwrap_or(f64::INFINITY)
    }

    fn fibres(
        &self,
        direction: FibreDirection,
        fixed: &[f64],
        limits: [f64; 2],
    ) -> Result<Vec<Fibre>, ContactError> {
        let fibres: Vec<_> = fixed
            .par_iter()
            .map(|&coordinate| self.fibre(direction, coordinate, limits))
            .collect();
        fibres.into_iter().collect()
    }

    fn blocked(&self, point: Point2) -> Result<bool, ContactError> {
        self.contact.blocked_at(self.pose(point)?)
    }
}

impl LevelContact<'_> {
    /// Query one certified contact fibre without building a complete level.
    pub fn chart_fibre(
        &self,
        chart: &dyn ChartGeometry,
        depth: f64,
        axis: AxisField<'_>,
        direction: FibreDirection,
        fixed: f64,
        limits: [f64; 2],
    ) -> Result<Fibre, ContactError> {
        ChartLevel::new(self, chart, depth, axis).fibre(direction, fixed, limits)
    }
}
