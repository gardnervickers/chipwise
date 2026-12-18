//! Clearance surfaces and fixed-obstacle certificates for canonical motion and lowering.

use std::{
    f64::consts::{FRAC_PI_4, TAU},
    ops::Range,
};

use chipwise_contact::{
    ClearanceChecker, ClearanceScene, ContactError, DistanceSource, ObstacleKind, PoseCurve,
    SweepOptions, ToolPose,
};
use chipwise_cutter::Assembly;
use chipwise_geom::{Aabb3, Point2, Point3, Unit2, Unit3, Vec2, Vec3};
use chipwise_kinematics::{
    LowerOptions, Lowered, LoweringError, MachineGeometry, MachineModel, PoseClearance, Setup,
};
use chipwise_stockview::{StockBlank, StockView};
use chipwise_toolpath::{Clearance, Toolpath, ValidateOptions};

use super::{ClearanceChoice, StandardLinker};
use crate::{
    chart::Chart,
    pipeline::{OpInput, PlanEnv, PlanError, PlanErrorKind, ResolvedPass, Stage},
};

/// Prepare clearance for machine lowering using the planner's part-frame scene.
///
/// Pass the applicable stock snapshot when stock is present. Use the returned
/// provider's [`ContactPoseClearance::lower`] method for output. It installs the
/// provider and supplies the material travel radius required by kinematics.
pub fn lowering_clearance<'a>(
    scene: &'a ClearanceScene<'a>,
    assembly: &'a Assembly,
    stock: Option<&'a dyn StockView>,
) -> Result<ContactPoseClearance<'a>, ContactError> {
    ContactPoseClearance::new(scene, assembly, stock, SweepOptions::default())
}

/// Contact-backed clearance for the actual reposition paths chosen by lowering.
/// In-process stock is a whole-tool obstacle for these non-cutting moves.
///
/// Use [`Self::lower`] for output. Callers using lower-level kinematics
/// entry points must install this provider and set
/// `LowerOptions::clearance_radius_mm` to at least [`Self::clearance_radius_mm`].
/// The radius makes the interpolation bounds cover the cutter, shank and
/// holder together. Stock should match reposition time. An earlier snapshot
/// is conservative and may block a motion through already removed material.
pub struct ContactPoseClearance<'a> {
    scene: &'a ClearanceScene<'a>,
    fixed: ClearanceChecker<'a>,
    stock: Option<ClearanceScene<'a>>,
    /// The stock's [chipwise_stockview::StockDistance::round_enclosure].
    stock_cylinder: Option<(Point3, Point3, f64)>,
    assembly: &'a Assembly,
    options: SweepOptions,
    radius: f64,
}

impl<'a> ContactPoseClearance<'a> {
    /// Prepare the fixed scene and optionally borrow a planning stock snapshot.
    ///
    /// Supply the snapshot whenever stock is present. The contact scene's
    /// Stock kind covers the non-cutting body. The stock snapshot also checks
    /// the cutting body during non-cutting reposition motion.
    pub fn new(
        scene: &'a ClearanceScene<'a>,
        assembly: &'a Assembly,
        stock: Option<&'a dyn StockView>,
        options: SweepOptions,
    ) -> Result<Self, ContactError> {
        let mut stock_cylinder = None;
        let stock = stock
            .map(|view| {
                let source = view
                    .distance_source()
                    .map_err(|error| ContactError::Clearance {
                        location: Point3::ZERO,
                        message: format!("Cannot query reposition stock: {error}"),
                    })?;
                stock_cylinder = source.round_enclosure();
                stock_scene(source, scene.backend())
            })
            .transpose()?;
        let mut clearance = Self::prepare(scene, assembly, stock, options)?;
        clearance.stock_cylinder = stock_cylinder;
        Ok(clearance)
    }

    /// Prepare using an already available distance source for the current stock.
    /// The separate stock source is checked against the whole assembly.
    pub fn from_stock_distance(
        scene: &'a ClearanceScene<'a>,
        assembly: &'a Assembly,
        stock: Option<&'a dyn DistanceSource>,
        options: SweepOptions,
    ) -> Result<Self, ContactError> {
        let stock = stock
            .map(|source| stock_scene(source, scene.backend()))
            .transpose()?;
        Self::prepare(scene, assembly, stock, options)
    }

    fn prepare(
        scene: &'a ClearanceScene<'a>,
        assembly: &'a Assembly,
        stock: Option<ClearanceScene<'a>>,
        options: SweepOptions,
    ) -> Result<Self, ContactError> {
        let radius = assembly_radius(assembly);
        if !radius.is_finite() {
            return Err(ContactError::Clearance {
                location: Point3::ZERO,
                message: "The tool assembly is too large to bound reposition travel.".into(),
            });
        }
        let fixed = ClearanceChecker::new(scene, assembly, options)?;
        Ok(Self {
            scene,
            fixed,
            stock,
            stock_cylinder: None,
            assembly,
            options,
            radius,
        })
    }

    /// Radius in mm enclosing every material point of the assembly about the tip.
    pub fn clearance_radius_mm(&self) -> f64 {
        self.radius
    }

    /// Lower paths sharing this assembly and scene with reposition clearance.
    ///
    /// Kinematics checks Start and Rewind motions, including their automatically
    /// chosen withdraw and approach, as well as expanded canonical repositions
    /// such as OrientationChange and End. An End reposition must be present in
    /// the canonical path for kinematics to expand it.
    pub fn lower(
        &self,
        paths: &[Toolpath],
        machine: &MachineModel,
        setup: &Setup,
        options: &LowerOptions,
    ) -> Result<Lowered, LoweringError> {
        let mut options = options.clone();
        if options.clearance_radius_mm.is_finite() && options.clearance_radius_mm >= 0.0 {
            options.clearance_radius_mm = options.clearance_radius_mm.max(self.radius);
        }
        chipwise_kinematics::lower(paths, machine, setup, &options, Some(self))
    }
}

impl PoseClearance for ContactPoseClearance<'_> {
    fn machine_geometry(&self, _tool: &str) -> Option<MachineGeometry<'_>> {
        Some(MachineGeometry {
            assembly: self.assembly,
            scene: self.scene,
            stock: self
                .stock
                .as_ref()
                .and_then(|scene| scene.obstacles().next())
                .map(|obstacle| obstacle.source),
        })
    }

    fn pose_margin(&self, tip: Point3, axis: Unit3) -> f64 {
        let fixed = self.fixed.pose_margin(tip, axis);
        let stock = self.stock.as_ref().map_or(f64::INFINITY, |scene| {
            ClearanceChecker::new(scene, self.assembly, self.options)
                .map_or(f64::NEG_INFINITY, |checker| checker.pose_margin(tip, axis))
        });
        fixed.min(stock) - self.options.required_margin
    }

    fn translation_is_clear(&self, from: Point3, to: Point3, axis: Unit3) -> bool {
        self.fixed.translation_is_clear(from, to, axis)
            && self.stock.as_ref().is_none_or(|scene| {
                ClearanceChecker::new(scene, self.assembly, self.options)
                    .is_ok_and(|checker| checker.translation_is_clear(from, to, axis))
            })
    }

    /// Every obstacle lies within some radius of the line, and the
    /// assembly's bounding cylinders stay farther from it than that, by the
    /// required margin and the turn's travel. A rotation about the line keeps
    /// each point's distance to it, so the one pose decides the whole turn.
    /// An obstacle's radius is that of its box's corners. Stock cut from a
    /// round blank also lies within a radius of the blank's axis, which
    /// bounds it more closely when the blank lies along the line.
    fn rotation_is_clear(
        &self,
        center: Point3,
        direction: Unit3,
        tip: Point3,
        axis: Unit3,
        travel: f64,
    ) -> bool {
        let d = direction.get();
        let off_line = |point: Point3| {
            let v = point - center;
            v - d * v.dot(d)
        };
        // Distance to the line is largest at an end of the axis.
        let blank = self.stock_cylinder.map(|(start, end, radius)| {
            let reach = off_line(start).length().max(off_line(end).length()) + radius;
            reach * (1.0 + 64.0 * f64::EPSILON)
        });
        let mut enclosing = 0.0_f64;
        for (scene, blank) in std::iter::once((self.scene, None))
            .chain(self.stock.as_ref().map(|scene| (scene, blank)))
        {
            for obstacle in scene.obstacles() {
                let Some(bounds) = obstacle.source.bounds() else {
                    continue;
                };
                let reach = (0..8)
                    .map(|i| {
                        let pick = |bit: usize, low: f64, high: f64| {
                            if i & bit == 0 { low } else { high }
                        };
                        let corner = Point3::new(
                            pick(1, bounds.min.x, bounds.max.x),
                            pick(2, bounds.min.y, bounds.max.y),
                            pick(4, bounds.min.z, bounds.max.z),
                        );
                        off_line(corner).length()
                    })
                    .fold(0.0, f64::max);
                let reach = blank.map_or(reach, |blank| reach.min(blank));
                enclosing = enclosing
                    .max(reach + obstacle.required_clearance + obstacle.allowance.max(0.0));
            }
        }
        // The nearest point of each band's axis segment to the line, less
        // the band's radius.
        let base = off_line(tip);
        let along = off_line(tip + axis.get()) - base;
        let nearest = self
            .assembly
            .bounding_cylinders()
            .iter()
            .map(|band| {
                let span = along.length_squared();
                let s = if span > 0.0 {
                    (-base.dot(along) / span).clamp(band.z_low, band.z_high)
                } else {
                    band.z_low
                };
                (base + along * s).length() - band.r_max
            })
            .fold(f64::INFINITY, f64::min);
        nearest.is_finite()
            && enclosing.is_finite()
            && nearest - travel >= enclosing + self.options.required_margin
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        let fixed = self.fixed.path_clear(poses, bounds);
        let stock = self.stock.as_ref().map_or(Ok(()), |scene| {
            ClearanceChecker::new(scene, self.assembly, self.options)
                .map_err(|_| 0_usize)?
                .path_clear(poses, bounds)
        });
        match (fixed, stock) {
            (Ok(()), result) | (result, Ok(())) => result,
            (Err(fixed), Err(stock)) => Err(fixed.min(stock)),
        }
    }
}

fn stock_scene<'a>(
    stock: impl DistanceSource + 'a,
    backend: chipwise_contact::ContactBackend,
) -> Result<ClearanceScene<'a>, ContactError> {
    let mut scene = ClearanceScene::with_backend(backend);
    scene.add_source("reposition stock", ObstacleKind::Fixture, stock, 0.0, 0.0)?;
    Ok(scene)
}

pub(super) fn assembly_radius(assembly: &Assembly) -> f64 {
    let radius = assembly
        .bounding_cylinders()
        .iter()
        .map(|band| band.z_low.abs().max(band.z_high.abs()).hypot(band.r_max))
        .fold(0.0, f64::max);
    radius * (1.0 + 16.0 * f64::EPSILON)
}

/// The automatic surface encloses the scene and stock. On a
/// cylindrical chart the stock's corners, `vertices[stock]`, may give way to
/// `round`, the ends of an axis and a radius holding all the stock, asked
/// for only there. Under a fixed tool axis they are cut down to the
/// incoming stock's proven `blank`.
pub(super) fn clearance_surface(
    passes: &[ResolvedPass],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    vertices: &[Point3],
    stock: Range<usize>,
    round: impl FnOnce() -> Option<(Point3, Point3, f64)>,
    blank: Option<StockBlank>,
    linker: &StandardLinker<'_>,
) -> Result<Clearance, PlanError> {
    let options = &linker.options;
    let first = passes.iter().flat_map(|pass| &pass.samples).next();
    let location = first.map(|sample| sample.tip);
    let error = || {
        PlanError::new(
            &job.op,
            Stage::Linking,
            location,
            PlanErrorKind::InvalidInput,
            "Supply finite clearance geometry with a positive radial size and usable support bounds.",
        )
    };
    let margin = options.clearance.safe_distance
        + options.stock.margin
        + job.clearance_margin
        + job.allowance
        + env.tolerance.total();
    let surface = match options.clearance.surface {
        ClearanceChoice::Explicit(Clearance::Plane { point, normal }) => Clearance::Plane {
            point,
            normal: Unit3::new(normal.get()).ok_or_else(error)?,
        },
        ClearanceChoice::Explicit(Clearance::Cylinder {
            point,
            axis,
            radius,
        }) => Clearance::Cylinder {
            point,
            axis: Unit3::new(axis.get()).ok_or_else(error)?,
            radius,
        },
        ClearanceChoice::Explicit(sphere @ Clearance::Sphere { .. }) => sphere,
        ClearanceChoice::Auto => {
            if !margin.is_finite()
                || margin <= 0.0
                || vertices.is_empty()
                || !vertices.iter().all(|point| point.is_finite())
            {
                return Err(error());
            }
            if let Some((point, axis, chart_radius)) = cylinder(job.chart) {
                let reach = |vertex: Point3| radial(vertex - point, axis).length();
                // Distance to a line is convex along the enclosure's spine.
                // Adding its radius covers even a skew capsule. Use the box
                // only without that proof: taking the tighter bound would
                // let the coordinate frame change the route for cross bars.
                let stock_reach = match round() {
                    Some((start, end, radius)) => {
                        (reach(start).max(reach(end)) + radius) * (1.0 + 64.0 * f64::EPSILON)
                    }
                    None => vertices[stock.clone()]
                        .iter()
                        .copied()
                        .map(reach)
                        .fold(0.0, f64::max),
                };
                let radius = vertices[..stock.start]
                    .iter()
                    .chain(&vertices[stock.end..])
                    .map(|vertex| reach(*vertex))
                    .fold(chart_radius.max(stock_reach), f64::max);
                Clearance::Cylinder {
                    point,
                    axis,
                    radius: radius + margin,
                }
            } else {
                let first = first.ok_or_else(error)?;
                let fixed = passes
                    .iter()
                    .flat_map(|pass| &pass.samples)
                    .all(|sample| first.axis.angle_to(&sample.axis) <= 1.0e-12);
                if fixed {
                    let normal = Unit3::new(first.axis.get()).ok_or_else(error)?;
                    let height = |vertex: Point3| (vertex - first.tip).dot(normal.get());
                    // The stock lies within its box and its proven blank,
                    // whose support turns with the part frame where the
                    // box's corners do not.
                    let corners = vertices[stock.clone()]
                        .iter()
                        .copied()
                        .map(height)
                        .fold(f64::NEG_INFINITY, f64::max);
                    let stock_along = blank.map_or(corners, |blank| {
                        corners.min(blank.support_from(first.tip, normal))
                    });
                    let along = vertices[..stock.start]
                        .iter()
                        .chain(&vertices[stock.end..])
                        .copied()
                        .map(height)
                        .fold(stock_along, f64::max);
                    Clearance::Plane {
                        point: first.tip + normal.get() * (along + margin),
                        normal,
                    }
                } else {
                    // The support centroid and maximum vertex radius commute
                    // with rigid workpiece frames. The enclosing ball also
                    // contains every convex combination of these vertices.
                    let center = vertices
                        .iter()
                        .enumerate()
                        .fold(first.tip, |center, (i, p)| {
                            center.lerp(*p, 1.0 / (i + 1) as f64)
                        });
                    let radius = vertices
                        .iter()
                        .map(|point| center.distance(*point))
                        .fold(0.0, f64::max);
                    Clearance::Sphere {
                        center,
                        radius: radius + margin,
                    }
                }
            }
        }
    };
    let mut surface = surface;
    for minimum in [
        options.clearance.minimum_transfer_plane_point,
        options.clearance.retract_floor_point,
    ]
    .into_iter()
    .flatten()
    {
        let Clearance::Plane { point, normal } = surface else {
            return Err(error());
        };
        // Links use the retract surface for entry, lateral clearance and
        // final withdrawal. Keep the automatic enclosure when it is higher.
        let extra = (minimum - point).dot(normal.get()) - options.clearance.retract_distance;
        surface = raise(surface, extra.max(0.0));
    }
    if options.clearance.surface == ClearanceChoice::Auto && !linker.retract_support.is_empty() {
        surface = over_fixtures(
            surface,
            &linker.retract_support,
            options.clearance.safe_distance,
            options.clearance.retract_distance,
        )
        .ok_or_else(error)?;
    }
    let valid = match surface {
        Clearance::Plane { point, .. } => point.is_finite(),
        Clearance::Cylinder { point, radius, .. }
        | Clearance::Sphere {
            center: point,
            radius,
        } => point.is_finite() && radius.is_finite() && radius > 0.0,
    };
    if valid { Ok(surface) } else { Err(error()) }
}

/// A keep-out raises the full retract in the coordinates of its actual
/// clearance surface. Plane height and distance to a line or point are
/// convex, so the greatest value over a mesh occurs at a vertex. The
/// linker adds the retract lift separately. Lower transfers still need
/// their own swept clearance proofs.
fn over_fixtures(
    surface: Clearance,
    meshes: &[&[Point3]],
    gap: f64,
    lift: f64,
) -> Option<Clearance> {
    let mut extra = 0.0_f64;
    for vertex in meshes.iter().flat_map(|mesh| mesh.iter()) {
        let required = height_above(surface, *vertex) + gap - lift;
        if !required.is_finite() {
            return None;
        }
        extra = extra.max(required);
    }
    Some(raise(surface, extra))
}

fn cylinder(chart: &dyn Chart) -> Option<(Point3, Unit3, f64)> {
    let period = chart.period()?;
    // A cylinder has one periodic arc-length coordinate and one axial
    // coordinate. Infer the centerline from the opposite points and verify
    // the quadrature at 90 degrees; a periodic chart alone is insufficient.
    let axial = match period.to_array() {
        [period, 0.0] if period.is_finite() && period > 0.0 => Vec2::Y,
        [0.0, period] if period.is_finite() && period > 0.0 => Vec2::X,
        _ => return None,
    };
    let q = chart.domain().map_or(Point2::ZERO, |box_| box_.center());
    let first = chart.lift(q, 0.0).ok()?;
    let quarter = chart.lift(q + period / 4.0, 0.0).ok()?;
    let half = chart.lift(q + period / 2.0, 0.0).ok()?;
    let point = first.point.midpoint(half.point);
    let radius = period.length() / TAU;
    let u = Unit3::new(first.point - point)?;
    let v = Unit3::new(quarter.point - point)?;
    let axis = Unit3::new(u.get().cross(v.get()))?;
    let axial = chart.lift_tangent(q, 0.0, Unit2::new(axial)?).ok()?;
    let relative_error = 1.0e-8;
    let distance_error =
        relative_error * radius + 64.0 * f64::EPSILON * first.point.abs().max_element().max(1.0);
    (u.get().dot(v.get()).abs() <= relative_error
        && u.angle_to(&first.normal) <= relative_error
        && v.angle_to(&quarter.normal) <= relative_error
        && axial.get().dot(axis.get()).abs() >= 1.0 - relative_error
        && (point.distance(first.point) - radius).abs() <= distance_error
        && (point.distance(quarter.point) - radius).abs() <= distance_error)
        .then_some((point, axis, radius))
}

pub(super) fn raise(surface: Clearance, distance: f64) -> Clearance {
    match surface {
        Clearance::Plane { point, normal } => Clearance::Plane {
            point: point + normal.get() * distance,
            normal,
        },
        Clearance::Cylinder {
            point,
            axis,
            radius,
        } => Clearance::Cylinder {
            point,
            axis,
            radius: radius + distance,
        },
        Clearance::Sphere { center, radius } => Clearance::Sphere {
            center,
            radius: radius + distance,
        },
    }
}

/// How far `point` stands outside `surface`: the distance `raise` would
/// move the surface to pass through it. Negative inside.
pub(super) fn height_above(surface: Clearance, point: Point3) -> f64 {
    match surface {
        Clearance::Plane { point: on, normal } => (point - on).dot(normal.get()),
        Clearance::Cylinder {
            point: on,
            axis,
            radius,
        } => radial(point - on, axis).length() - radius,
        Clearance::Sphere { center, radius } => point.distance(center) - radius,
    }
}

pub(super) fn exit(surface: Clearance, pose: ToolPose) -> Option<ToolPose> {
    let pad = roundoff(surface, pose.tip, pose.tip);
    let direction = pose.axis.get();
    // Round off to the outside. The unpadded surface remains a strict lower
    // boundary for the subsequent exterior chord query.
    let travel = match raise(surface, 4.0 * pad) {
        Clearance::Plane { point, normal } => {
            let offset = (point - pose.tip).dot(normal.get());
            if offset <= 0.0 {
                return Some(pose);
            }
            let slope = direction.dot(normal.get());
            if slope <= 0.0 {
                return None;
            }
            offset / slope
        }
        Clearance::Sphere { center, radius } => radial_exit(pose.tip - center, direction, radius)?,
        Clearance::Cylinder {
            point,
            axis,
            radius,
        } => radial_exit(
            radial(pose.tip - point, axis),
            radial(direction, axis),
            radius,
        )?,
    };
    let tip = pose.tip + direction * travel;
    (tip.is_finite() && chord_outside(surface, tip, tip)).then_some(ToolPose { tip, ..pose })
}

fn radial_exit(offset: Vec3, direction: Vec3, radius: f64) -> Option<f64> {
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let offset = offset / radius;
    let outside = offset.length_squared() - 1.0;
    if outside >= 0.0 {
        return Some(0.0);
    }
    let speed = direction.length();
    if speed <= 1.0e-14 {
        return None;
    }
    let b = offset.dot(direction / speed);
    let root = (b * b - outside).sqrt();
    let exit = if b >= 0.0 {
        -outside / (root + b)
    } else {
        root - b
    };
    Some(exit * (radius / speed))
}

/// The tool turned rigidly about a cylinder clearance's axis, as a rotary
/// table turns it: tip and tool axis rotate together, so a tool pointing
/// away from the axis stays radial and every point of it stays at least as
/// far from the axis as its tip.
#[derive(Clone, Copy, Debug)]
pub(super) struct Turn {
    center: Point3,
    line: Unit3,
    start: ToolPose,
    angle: f64,
    travel: f64,
    radius: f64,
}

impl Turn {
    /// The turn about `surface`'s axis that carries `from` round to the
    /// angle of `to`, when `surface` is a cylinder and both poses point
    /// straight away from its axis. `radius` bounds the tool's material
    /// distance from its tip. `None` for any other pair.
    pub(super) fn radial(
        surface: Clearance,
        from: ToolPose,
        to: ToolPose,
        radius: f64,
    ) -> Option<Self> {
        let Clearance::Cylinder {
            point: center,
            axis: line,
            ..
        } = surface
        else {
            return None;
        };
        let outward = |pose: ToolPose| {
            let out = Unit3::new(radial(pose.tip - center, line))?;
            (pose.axis.get().dot(out.get()) >= 1.0 - RADIAL_COS_EPS).then_some(out)
        };
        let (u, v) = (outward(from)?, outward(to)?);
        let angle =
            chipwise_trig::atan2(u.get().cross(v.get()).dot(line.get()), u.get().dot(v.get()));
        let reach = radial(from.tip - center, line).length() + radius;
        let travel = angle.abs() * reach;
        travel.is_finite().then_some(Self {
            center,
            line,
            start: from,
            angle,
            travel,
            radius,
        })
    }

    fn rotate(&self, offset: Vec3, s: f64) -> Vec3 {
        // Rodrigues' rotation about the unit line.
        let k = self.line.get();
        let (sin, cos) = chipwise_trig::sin_cos(self.angle * s);
        offset * cos + k.cross(offset) * sin + k * k.dot(offset) * (1.0 - cos)
    }

    /// The pose at the end of the turn.
    pub(super) fn end(&self) -> ToolPose {
        self.pose(1.0)
    }

    /// A box holding every point of the tool along the turn, for poses
    /// [Self::poses] gives at the same `step`.
    pub(super) fn bounds(&self, step: f64) -> Aabb3 {
        let poses = self.poses(step);
        let span = self.angle.abs() / (poses.len() - 1) as f64;
        let tip = radial(self.start.tip - self.center, self.line).length();
        // Between two poses the tip arc bulges past their chord by its sag.
        let sag = tip * (1.0 - chipwise_trig::cos(0.5 * span));
        Aabb3::from_points(poses.iter().map(|pose| pose.tip)).expanded(self.radius + sag)
    }

    /// Poses along the turn, at most `step` radians apart.
    pub(super) fn poses(&self, step: f64) -> Vec<ToolPose> {
        let count = (self.angle.abs() / step).ceil().max(1.0) as usize;
        (0..=count)
            .map(|i| self.pose(i as f64 / count as f64))
            .collect()
    }
}

/// How far a tool axis may lean off the outward radial and still count as
/// radial, as `1 - cos` of the angle (about 0.03 degrees).
const RADIAL_COS_EPS: f64 = 1e-7;

impl PoseCurve for Turn {
    fn pose(&self, s: f64) -> ToolPose {
        let s = s.clamp(0.0, 1.0);
        let axis = Unit3::new(self.rotate(self.start.axis.get(), s)).unwrap_or(self.start.axis);
        ToolPose {
            tip: self.center + self.rotate(self.start.tip - self.center, s),
            axis,
        }
    }

    fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
        if !s0.is_finite() || !s1.is_finite() {
            return f64::INFINITY;
        }
        let span = (s1.clamp(0.0, 1.0) - s0.clamp(0.0, 1.0)).abs();
        self.travel * span + 64.0 * f64::EPSILON * (self.travel + self.radius)
    }

    fn covered_radius(&self) -> Option<f64> {
        Some(self.radius)
    }
}

fn radial(offset: Vec3, axis: Unit3) -> Vec3 {
    let axis = axis.get().normalize();
    offset - axis * offset.dot(axis)
}

fn roundoff(surface: Clearance, from: Point3, to: Point3) -> f64 {
    let (center, radius) = match surface {
        Clearance::Plane { point, .. } => (point, 0.0),
        Clearance::Cylinder { point, radius, .. } => (point, radius),
        Clearance::Sphere { center, radius } => (center, radius),
    };
    128.0
        * f64::EPSILON
        * from
            .abs()
            .max(to.abs())
            .max(center.abs())
            .max_element()
            .max(radius)
            .max(1.0)
}

/// The minimum support on a chord is an endpoint for a plane and the
/// closest point of the radial-space chord for a cylinder or sphere.
pub(super) fn chord_outside(surface: Clearance, from: Point3, to: Point3) -> bool {
    match surface {
        Clearance::Plane { point, normal } => {
            // Signed height is affine, so two strictly exterior endpoints
            // prove the whole segment. Each dot product depends only on its
            // own endpoint and the plane, just as when exit padded it.
            [from, to]
                .into_iter()
                .all(|tip| (tip - point).dot(normal.get()) > roundoff(surface, tip, tip))
        }
        Clearance::Sphere { center, radius } => {
            chord_radius(from - center, to - center) > radius + roundoff(surface, from, to)
        }
        Clearance::Cylinder {
            point,
            axis,
            radius,
        } => {
            chord_radius(radial(from - point, axis), radial(to - point, axis))
                > radius + roundoff(surface, from, to)
        }
    }
}

fn chord_radius(start: Vec3, end: Vec3) -> f64 {
    let scale = start.abs().max(end.abs()).max_element();
    if scale == 0.0 {
        return 0.0;
    }
    let a = start / scale;
    let b = end / scale;
    let delta = b - a;
    let fraction = if delta == Vec3::ZERO {
        0.0
    } else {
        (-a.dot(delta) / delta.length_squared()).clamp(0.0, 1.0)
    };
    a.lerp(b, fraction).length() * scale
}

/// Produces an exterior chord or an exterior tangential polygon. Every
/// returned segment is checked analytically against the requested surface.
/// The route excludes `from` and includes `to`.
pub(super) fn transfer(surface: Clearance, from: Point3, to: Point3) -> Option<Vec<Point3>> {
    let continuity = ValidateOptions::default().continuity;
    if chord_outside(surface, from, to) {
        return Some(if from.distance(to) > continuity {
            vec![to]
        } else {
            Vec::new()
        });
    }
    if !(chord_outside(surface, from, from) && chord_outside(surface, to, to)) {
        return None;
    }
    let (center, axis, radius) = match surface {
        Clearance::Plane { .. } => return None,
        Clearance::Cylinder {
            point,
            axis,
            radius,
        } => (point, Some(axis), radius),
        Clearance::Sphere { center, radius } => (center, None, radius),
    };
    let foot = |tip: Point3| axis.map_or(center, |axis| tip - radial(tip - center, axis));
    let a = foot(from);
    let b = foot(to);
    let p = from - a;
    let q = to - b;
    let u = Unit3::new(p)?;
    let v = Unit3::new(q)?;
    let angle = u.angle_to(&v);
    let x = u.get();
    let cross = x.cross(v.get());
    let tangent = Unit3::new(cross.cross(x))
        .map(Unit3::get)
        .unwrap_or_else(|| {
            axis.map_or_else(|| u.any_orthonormal_pair().0.get(), |a| a.get().cross(x))
        });
    let intervals = (angle / FRAC_PI_4).ceil().max(1.0) as u32;
    let step = angle / f64::from(intervals);
    let outer = p
        .length()
        .max(q.length())
        .max(radius + 16.0 * roundoff(surface, from, to));
    let tangent_radius = outer / (step / 2.0).cos();
    let position = |fraction: f64, r: f64| {
        let (sin, cos) = (angle * fraction).sin_cos();
        a.lerp(b, fraction) + (x * cos + tangent * sin) * r
    };
    let mut route = vec![a + x * outer];
    for i in 0..intervals {
        let halfway = (f64::from(i) + 0.5) / f64::from(intervals);
        let end = f64::from(i + 1) / f64::from(intervals);
        route.push(position(halfway, tangent_radius));
        route.push(if i + 1 == intervals {
            b + v.get() * outer
        } else {
            position(end, outer)
        });
    }
    let mut previous = from;
    route.retain(|&point| {
        let distinct = point.distance(previous) > continuity && point.distance(to) > continuity;
        if distinct {
            previous = point;
        }
        distinct
    });
    route.push(to);
    std::iter::once(from)
        .chain(route.iter().copied())
        .zip(route.iter().copied())
        .all(|(a, b)| chord_outside(surface, a, b))
        .then_some(route)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::CylinderChart;

    #[test]
    fn full_withdrawal_clears_fixture_vertices_in_the_resolved_surface_frame() {
        let point = Point3::new(7., -9., 13.);
        let axis = Unit3::new(Vec3::new(2., 3., -5.)).unwrap();
        let axial = axis.get();
        let radial = axial.cross(Vec3::Z).normalize();
        let near = [point + axial + radial];
        let bar = [point + 8. * axial + 6. * radial, point - 10. * radial];
        for (surface, expected) in [
            (
                Clearance::Plane {
                    point: point + 4. * axial,
                    normal: axis,
                },
                7.,
            ),
            (
                Clearance::Cylinder {
                    point,
                    axis,
                    radius: 4.,
                },
                9.,
            ),
            (
                Clearance::Sphere {
                    center: point,
                    radius: 4.,
                },
                9.,
            ),
        ] {
            let raised = over_fixtures(surface, &[&near, &bar], 2., 3.).unwrap();
            assert!((height_above(raised, point) + expected).abs() < 1e-10);
            let full = raise(raised, 3.);
            let closest = bar
                .iter()
                .map(|p| -height_above(full, *p))
                .fold(f64::INFINITY, f64::min);
            assert!((closest - 2.).abs() < 1e-10);
            assert_eq!(over_fixtures(surface, &[&near], 2., 3.), Some(surface));
            assert!(over_fixtures(surface, &[&[Point3::NAN]], 2., 3.).is_none());
        }
    }

    #[test]
    fn automatic_rotary_geometry_follows_the_chart_frame() {
        let origin = Point3::new(11.0, -17.0, 8.0);
        let axis = Unit3::new(Vec3::new(2.0, 3.0, 4.0)).unwrap();
        let chart = CylinderChart::new(origin, axis, 6.0, 1.8).unwrap();
        let (point, inferred, radius) = cylinder(&chart).unwrap();
        assert!(point.distance(origin) < 1e-12);
        assert!(inferred.angle_to(&axis) < 1e-12);
        assert!((radius - 6.0).abs() < 1e-12);
    }

    #[test]
    fn plane_transfers_keep_both_exits_at_the_requested_height() {
        for normal in [Unit3::Z, Unit3::new(Vec3::new(2., -1., 3.)).unwrap()] {
            let point = Point3::new(-2., 1., 3.);
            let surface = Clearance::Plane { point, normal };
            let along = normal.any_orthonormal_pair().0.get();
            let station = |x: f64| point + along * x;
            let lift = |x| {
                exit(
                    surface,
                    ToolPose {
                        tip: station(x) - normal.get() * 5.,
                        axis: normal,
                    },
                )
                .unwrap()
                .tip
            };
            let near = lift(1.);
            let far = lift(160.);
            for (a, b) in [(near, far), (far, near), (lift(-160.), far)] {
                assert_eq!(transfer(surface, a, b), Some(vec![b]));
                for tip in [a, b] {
                    let height = height_above(surface, tip);
                    assert!(height > 0. && height < 1e-9);
                }
            }
            assert_eq!(transfer(surface, near, near), Some(Vec::new()));
            // Touching either endpoint or falling below remains inadmissible.
            for on in [station(1.), station(160.), point - normal.get()] {
                assert!(transfer(surface, near, on).is_none());
                assert!(transfer(surface, on, far).is_none());
            }
        }
    }

    #[test]
    fn radial_route_stays_strictly_exterior_across_a_diameter() {
        let axis = Unit3::new(Vec3::new(1.0, 2.0, 3.0)).unwrap();
        let direction = axis.any_orthonormal_pair().0;
        let center = Point3::new(-3.0, 8.0, 4.0);
        let cylinder = Clearance::Cylinder {
            point: center,
            axis,
            radius: 5.0,
        };
        let sphere = Clearance::Sphere {
            center,
            radius: 5.0,
        };
        for surface in [cylinder, sphere] {
            let a = exit(
                surface,
                ToolPose {
                    tip: center,
                    axis: direction,
                },
            )
            .unwrap();
            let b = exit(
                surface,
                ToolPose {
                    tip: center + axis.get(),
                    axis: Unit3::new(-direction.get()).unwrap(),
                },
            )
            .unwrap();
            assert!(!chord_outside(surface, a.tip, b.tip));
            let route = transfer(surface, a.tip, b.tip).unwrap();
            assert_eq!(route.last(), Some(&b.tip));
            for (start, end) in std::iter::once(a.tip)
                .chain(route.iter().copied())
                .zip(&route)
            {
                assert!(chord_outside(surface, start, *end));
            }
        }
    }
}
