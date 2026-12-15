//! The planning chart and fixed tool axis an operation plans in, resolved
//! once by dispatch before its strategy runs.

use chipwise_camcore::{axis::Fixed, chart::PlaneChart, link::LinkOptions};
use chipwise_geom::{Chart, Part as PartFrame, Point3, PointIn, Rigid, Unit3, Vec3};
use serde_json::Value;

use super::environment;
use crate::{Bounds, Setup, Stock};

/// Chart origin and axes in the part frame, and the fixed tool axis.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct OperationFrame {
    pub frame: Rigid<Chart, PartFrame>,
    pub axis: Unit3,
}

impl OperationFrame {
    pub fn chart(&self) -> PlaneChart {
        PlaneChart::new(self.frame)
    }

    pub fn policy(&self) -> Fixed {
        Fixed(self.axis)
    }

    /// A clearance height sets a lower bound on full withdrawals in this
    /// chart. Keep the linker's additive safety margins and the separate
    /// retract height for lower transfers unchanged.
    pub(super) fn raise_clearance(&self, links: &mut LinkOptions, z: f64) {
        let floor = self
            .frame
            .apply_point(PointIn::new(Point3::Z * z))
            .into_inner();
        let current = &mut links.clearance.retract_floor_point;
        if current.is_none_or(|at| (floor - at).dot(self.axis.get()) > 0.) {
            *current = Some(floor);
        }
    }
}

/// Which coordinate definition a strategy uses for its nominal frame.
#[derive(Clone, Copy, Default)]
pub(crate) enum FrameBasis {
    #[default]
    Operation,
    Mounted,
    WorkOrigin,
    ResolvedRotation,
    JobSetup,
}

/// Setup data a frame is derived from.
pub(crate) struct FrameSources<'a> {
    pub basis: FrameBasis,
    pub operation_setup: &'a Value,
    pub resolved_setup: &'a Value,
    pub setup: &'a Setup,
    pub part: Bounds,
    pub stock: &'a Stock,
}

/// Resolve the frame each strategy derived for itself before it was resolved
/// here. A failure is kept as the strategy's message so the strategy reports
/// it with its own error kind and location.
pub(crate) fn resolve(sources: &FrameSources<'_>) -> Result<OperationFrame, String> {
    match sources.basis {
        FrameBasis::Mounted => mounted(sources.resolved_setup),
        FrameBasis::WorkOrigin => work_origin(sources.operation_setup),
        FrameBasis::ResolvedRotation => resolved_rotation(sources.resolved_setup),
        FrameBasis::JobSetup => recomputed(sources.setup, sources.part, sources.stock),
        FrameBasis::Operation => environment::operation_frame(sources.operation_setup)
            .map(|(frame, axis)| OperationFrame { frame, axis }),
    }
}

/// Chamfer: resolved-setup origin and the mounted work axes.
fn mounted(resolved_setup: &Value) -> Result<OperationFrame, String> {
    let origin: [f64; 3] = serde_json::from_value(resolved_setup["origin_model"].clone())
        .map_err(|error| format!("Setup origin: {error}"))?;
    let mount = environment::setup_mount(resolved_setup)?;
    let [x, y, z] = [0, 4, 8].map(|i| {
        let r = mount.work_from_part;
        Unit3::new(Vec3::new(r[i], r[i + 1], r[i + 2]))
            .ok_or_else(|| "Invalid setup axes".to_string())
    });
    let frame = Rigid::from_axes(Point3::from_array(origin), x?, y?, 1e-9)
        .map_err(|error| error.to_string())?;
    Ok(OperationFrame { frame, axis: z? })
}

/// Roughing: the work origin recovered from the operation mount.
fn work_origin(operation_setup: &Value) -> Result<OperationFrame, String> {
    let setup = environment::setup_mount(operation_setup)?;
    let [xx, xy, xz, tx, yx, yy, yz, ty, zx, zy, zz, tz, ..] = setup.work_from_part;
    let x = Vec3::new(xx, xy, xz);
    let y = Vec3::new(yx, yy, yz);
    let z = Vec3::new(zx, zy, zz);
    let unit = |axis| Unit3::new(axis).ok_or_else(|| "Invalid roughing setup axis.".to_string());
    let origin = -(x * tx + y * ty + z * tz);
    let frame =
        Rigid::from_axes(origin, unit(x)?, unit(y)?, 1e-8).map_err(|error| error.to_string())?;
    Ok(OperationFrame {
        frame,
        axis: unit(z)?,
    })
}

/// Swarf: the resolved setup rotation rather than the operation's.
fn resolved_rotation(resolved_setup: &Value) -> Result<OperationFrame, String> {
    let rows: [[f64; 3]; 3] = serde_json::from_value(resolved_setup["rotation"].clone())
        .map_err(|err| format!("Swarf setup rotation: {err}"))?;
    let origin: [f64; 3] = serde_json::from_value(resolved_setup["origin_model"].clone())
        .map_err(|err| format!("Swarf setup origin: {err}"))?;
    let [Some(x), Some(y), Some(z)] = rows.map(|row| Unit3::new(Point3::from_array(row))) else {
        return Err("Invalid swarf setup frame".into());
    };
    let frame =
        Rigid::from_axes(Point3::from_array(origin), x, y, 1e-9).map_err(|err| err.to_string())?;
    Ok(OperationFrame { frame, axis: z })
}

/// Rest: setup coordinates recomputed from the setup.
fn recomputed(setup: &Setup, part: Bounds, stock: &Stock) -> Result<OperationFrame, String> {
    let setup = crate::plan::setup_coordinates(part, stock, setup)?;
    let [Some(x), Some(y), Some(z)] = setup.rotation.map(|v| Unit3::new(Point3::from_array(v)))
    else {
        return Err("Invalid setup tool frame".into());
    };
    let frame = Rigid::from_axes(Point3::from_array(setup.origin_model), x, y, 1e-9)
        .map_err(|error| error.to_string())?;
    Ok(OperationFrame { frame, axis: z })
}

#[cfg(test)]
mod tests {
    use chipwise_geom::{PointIn, UnitIn};
    use serde_json::json;

    use super::*;
    use crate::Job;

    const IDENTITY: [[f64; 3]; 3] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

    fn setup_value(rotation: [[f64; 3]; 3], origin: [f64; 3]) -> Value {
        json!({ "rotation": rotation, "origin_model": origin })
    }

    fn resolve_kind(kind: &str, operation_setup: &Value, resolved_setup: &Value) -> OperationFrame {
        let job = Job::default();
        resolve(&FrameSources {
            basis: super::super::spec::spec(kind).unwrap().frame_basis,
            operation_setup,
            resolved_setup,
            setup: &Setup::default(),
            part: Bounds {
                min: [-10., -5., -4.],
                max: [10., 5., 0.],
            },
            stock: &job.stock,
        })
        .unwrap()
    }

    fn assert_frame(frame: OperationFrame, rotation: [[f64; 3]; 3], origin: [f64; 3], tol: f64) {
        let at = |p: [f64; 3]| {
            frame
                .frame
                .apply_point(PointIn::new(Point3::from_array(p)))
                .into_inner()
        };
        let [x, y, z] = rotation.map(Point3::from_array);
        let origin = Point3::from_array(origin);
        assert!(at([0.; 3]).distance(origin) < tol, "{frame:?}");
        assert!(at([1., 0., 0.]).distance(origin + x) < tol, "{frame:?}");
        assert!(at([0., 1., 0.]).distance(origin + y) < tol, "{frame:?}");
        let normal = frame.frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
        assert!(normal.get().distance(z) < tol, "{frame:?}");
        assert!(frame.axis.get().distance(z) < tol, "{frame:?}");
        assert_eq!(frame.policy().0, frame.axis);
    }

    fn tilted() -> [[f64; 3]; 3] {
        let (s, c) = 30_f64.to_radians().sin_cos();
        [[1., 0., 0.], [0., c, -s], [0., s, c]]
    }

    #[test]
    fn plain_setup_plans_on_the_part_z_plane_with_a_fixed_z_axis() {
        let setup = setup_value(IDENTITY, [1., 2., 3.]);
        assert_frame(
            resolve_kind("facing", &setup, &setup),
            IDENTITY,
            [1., 2., 3.],
            1e-12,
        );
    }

    #[test]
    fn indexed_operation_setup_rotates_the_chart_and_axis() {
        let operation = setup_value(tilted(), [0., 4., -1.]);
        let resolved = setup_value(IDENTITY, [9., 9., 9.]);
        assert_frame(
            resolve_kind("flat_finish", &operation, &resolved),
            tilted(),
            [0., 4., -1.],
            1e-12,
        );
    }

    #[test]
    fn swarf_and_chamfer_keep_the_resolved_setup_frame() {
        let operation = setup_value(tilted(), [0., 4., -1.]);
        let resolved = setup_value(IDENTITY, [1., 2., 3.]);
        for kind in ["swarf_finish", "edge_chamfer"] {
            assert_frame(
                resolve_kind(kind, &operation, &resolved),
                IDENTITY,
                [1., 2., 3.],
                1e-12,
            );
        }
    }

    #[test]
    fn roughing_recovers_the_operation_work_origin_from_its_mount() {
        let operation = setup_value(tilted(), [0., 4., -1.]);
        let resolved = setup_value(IDENTITY, [1., 2., 3.]);
        assert_frame(
            resolve_kind("roughing", &operation, &resolved),
            tilted(),
            [0., 4., -1.],
            1e-12,
        );
    }

    #[test]
    fn rest_recomputes_setup_coordinates_with_the_job_origin() {
        let job = Job::default();
        let part = Bounds {
            min: [-10., -5., -4.],
            max: [10., 5., 0.],
        };
        let setup = Setup::default();
        let expected = crate::plan::setup_coordinates(part, &job.stock, &setup).unwrap();
        let ignored = setup_value(tilted(), [7., 7., 7.]);
        for kind in ["rest", "rest_rough", "pencil"] {
            assert_frame(
                resolve_kind(kind, &ignored, &ignored),
                expected.rotation,
                expected.origin_model,
                1e-12,
            );
        }
    }
}
