//! Resolve an operation's planning coordinates independently of the physical mount.

use crate::spec::OpKind;
use chipwise_geom::{Aabb3, Point3, PointIn, Unit3};
use chipwise_kinematics::{JointName, Joints, MachineModel, RotaryTravel, Setup};
use chipwise_ops_rotary::indexed::{self, Index};
use chipwise_stockview::StockBlank;
use chipwise_tools::RotarySide;
use serde_json::{Value, json};

use super::{ChainGeometry, NextPlanError, environment, input_error};
use crate::{Bounds, Job, Operation, Orientation, Part, Planned, plan};

/// Only opposing normals reverse the handedness of the *same* cutting
/// plane. A change of planes has no such correspondence. Translation and
/// the choice between equivalent joint solutions do not change the normal.
pub(crate) fn opposed(job: &Job, op: &Operation, next: Option<Orientation>) -> Option<bool> {
    let machine = crate::catalogs::job_rotary_model(job).ok()?;
    let setup = job.setups.iter().find(|setup| setup.id == op.setup)?;
    let mount = environment::mount_from_rows(setup.axes.rows().ok()?, [0.; 3]);
    let axis = |request| {
        indexed::resolve(&machine, &mount, request, [0.; 6])
            .ok()
            .map(|i| i.axis)
    };
    Some(std::f64::consts::PI - axis(op.orientation)?.angle_to(&axis(next)?) <= 1e-9)
}

pub(crate) fn resolve(
    machine: &MachineModel,
    mount: &Setup,
    operation: &Operation,
    near: Joints,
) -> Result<Index, NextPlanError> {
    // Setup-only adapters would otherwise ignore the selected angle. Both
    // target resolution and planning must agree with the workbench dial.
    if operation.orientation.is_some()
        && !super::spec::turns_during_cut(operation.kind)
        && !operation.kind.spec().indexes()
    {
        return Err(input_error(
            operation,
            "This toolpath cuts only along the setup Z axis. Set its tool direction to Setup Z.",
        ));
    }
    indexed::resolve(machine, mount, operation.orientation, near).map_err(|error| {
        NextPlanError::Index {
            operation: operation.id.clone(),
            source: error.into(),
        }
    })
}

impl Planned {
    /// Preview only the rotary index, using the physical mounting and preceding
    /// machine position from this revision's planning order.
    pub fn axis_preview(
        &self,
        operation: &Operation,
        orientation: Option<Orientation>,
    ) -> Result<Value, String> {
        let machine = crate::catalogs::job_rotary_model(&self.job)?;
        let setup = self.plan["setups"]
            .as_array()
            .and_then(|setups| setups.iter().find(|setup| setup["id"] == operation.setup))
            .ok_or("Operation has no resolved mounting")?;
        let mount = environment::setup_mount(setup)?;
        let operations = setup["operations"]
            .as_array()
            .ok_or("Missing setup operations")?;
        let at = operations
            .iter()
            .position(|op| op["id"] == operation.id)
            .ok_or("Operation has no resolved geometry in this setup")?;
        // The planning loop advances only when an operation produces a path.
        let previous = operations[..at]
            .iter()
            .rev()
            .find_map(|op| op["readouts"]["rotaryIndex"].as_object());
        let mut near = [0.; 6];
        if let Some(previous) = previous {
            for rotary in machine.rotaries() {
                near[rotary.name.index()] = previous
                    .get(&rotary.name.as_str().to_ascii_uppercase())
                    .and_then(Value::as_f64)
                    .ok_or("Invalid planned rotary index")?;
            }
        }
        let resolve = |request| indexed::resolve(&machine, &mount, request, near);
        let (axis, index, error, mut codes) = match resolve(orientation) {
            Ok(index) => (index.axis, index, 0., Vec::new()),
            Err(indexed::IndexError::Unreachable {
                axis,
                nearest,
                error_rad,
            }) => {
                let index = resolve(Some(Orientation::ToolAxis {
                    axis: nearest.get().to_array(),
                    from: None,
                }))
                .map_err(|error| error.to_string())?;
                (axis, index, error_rad.to_degrees(), vec!["unreachable"])
            }
            Err(error) => return Err(error.to_string()),
        };
        if orientation.is_some() && machine.rotaries().is_empty() {
            codes.push("rotary_required");
        }
        // An unchanged request has a checked whole-setup realization.
        // A hypothetical edit can only preview a local geometric lift.
        let selected = self.motion.index(&operation.setup, &operation.id);
        let angles = selected
            .filter(|_| orientation == operation.orientation)
            .unwrap_or(index.joints);
        let current = if let Some(joints) = selected {
            words(&machine, joints)
        } else if operation.readouts["rotaryIndex"].is_object() {
            operation.readouts["rotaryIndex"].clone()
        } else {
            resolve(operation.orientation)
                .ok()
                .map_or(Value::Null, |index| words(&machine, index.joints))
        };
        Ok(json!({
            "orientation": orientation, "axis": axis.get().to_array(),
            "nearestAxis": index.axis.get().to_array(), "angles": words(&machine, angles),
            "previousAngles": current, "inTravel": codes.is_empty(), "errorDeg": error, "codes": codes,
            "dial": single_a_dial(&machine),
        }))
    }
}

// The dial works in the zero-angle work frame, where the spindle is +Z.
// Its positive direction follows the physical sign, including inverse table motion.
fn single_a_dial(machine: &MachineModel) -> Option<Value> {
    let [rotary] = machine.rotaries() else {
        return None;
    };
    if rotary.name != JointName::A {
        return None;
    }
    let direction = rotary.direction.get();
    let table = rotary.side == RotarySide::Table;
    let travel = match rotary.travel {
        RotaryTravel::Continuous => None,
        RotaryTravel::Limited { min, max } => Some([min, max]),
    };
    Some(json!({
        "direction": direction.to_array(),
        "point": rotary.pivot,
        "sign": rotary.sign,
        "table": table,
        "travel": travel,
    }))
}

// Geometry explicitly drawn for an index uses that chart. Generated planar
// levels are recalculated and generated outside loops are sectioned anew.
pub(crate) fn prepare(
    index: Index,
    mount: &Setup,
    physical_setup: &Value,
    operation: &Operation,
    target: &mut Value,
    part: &Part,
    job: &Job,
    stock: Bounds,
    library: &Value,
    chain_geometry: &ChainGeometry,
) -> Result<Option<Value>, NextPlanError> {
    let invalid = |message| input_error(operation, message);
    let base_axis = Unit3::new(Point3::from_array([
        mount.work_from_part[8],
        mount.work_from_part[9],
        mount.work_from_part[10],
    ]))
    .ok_or_else(|| invalid("Invalid setup axis".to_owned()))?;
    if index.axis.angle_to(&base_axis) <= 1e-9 {
        return Ok(None);
    }
    if operation
        .overrides
        .get(crate::spec::params::COMPENSATION.key())
        .is_some_and(|value| value == "wear")
    {
        return Err(invalid(
            "Indexed wear compensation requires a rotated work plane".into(),
        ));
    }
    let mut setup = physical_setup.clone();
    let rotation = index.frame.to_matrix().to_cols_array_2d();
    setup["rotation"] = json!(
        rotation[..3]
            .iter()
            .map(|col| &col[..3])
            .collect::<Vec<_>>()
    );
    setup["stock"] = json!(
        plan::stock_bounds(stock, &setup, false)
            .ok_or_else(|| { invalid("Missing indexed stock bounds".into()) })?
    );
    // The side-depth shortcut is specific to the nominal setup axis.
    // Checked links and cuts still see the original part-frame fixture meshes.
    setup["vise_lowest_side_z"] = Value::Null;
    let (env, _) = chain_geometry
        .environment(part, job, library)
        .map_err(invalid)?;
    let origin = index
        .frame
        .apply_point(PointIn::new(Point3::ZERO))
        .into_inner();
    set_stock_height_levels(&mut setup, env.blank, origin, index.axis);
    let to_chart = index.frame.inverse();
    let bounds = Aabb3::from_points(
        env.part
            .vertices()
            .iter()
            .map(|&p| to_chart.apply_point(PointIn::new(p)).into_inner()),
    );
    let (bottom, top) = (bounds.min.z, bounds.max.z);
    setup["selection_part_bounds"] = json!(Bounds {
        min: bounds.min.to_array(),
        max: bounds.max.to_array(),
    });
    setup["part_bounds"]["min"][2] = json!(bottom);
    setup["part_bounds"]["max"][2] = json!(top);
    // Geometry authored in the index chart, by a user or by the default plan.
    let direct = target["index_chart"] == true
        || operation.geometry.is_some() && operation.targets.is_none();
    if !direct && let Some(hint) = crate::operation_targets::indexed_hole_hint(operation.kind) {
        return Err(invalid(hint.into()));
    }
    if !direct {
        match operation.kind {
            OpKind::Facing => {
                target["floor_z"] = json!(top);
                target["target_faces"] = json!([]);
            }
            OpKind::OutsideProfile => {
                if super::contour::has_walls(target)
                    || operation.targets.is_some()
                    || operation.geometry.is_some()
                {
                    return Err(invalid(
                        "Supply an authored contour in the indexed chart for this selection".into(),
                    ));
                }
                let floor = operation
                    .overrides
                    .get(crate::spec::params::FLOOR_Z.key())
                    .and_then(Value::as_f64)
                    .unwrap_or_else(|| (bottom + 0.5).min(top));
                let profile = plan::indexed_profile(part, &setup, floor)
                    .map_err(invalid)?
                    .ok_or_else(|| {
                        invalid("The indexed section has no resolved outside contour".into())
                    })?;
                for (key, value) in profile.as_object().expect("resolved outside profile") {
                    if key != "kind" {
                        target[key] = value.clone();
                    }
                }
                target["top_z"] = json!(top);
                target["full_depth_z"] = setup["stock"]["min"][2].clone();
            }
            crate::spec::targets::ROUGHING => {
                // Clear from the stock top seen at the index down to the
                // part, or on a rotary down to its axis: the sides at other
                // angles reach what lies beyond it (#311). The user's own
                // floor still wins. Recognized levels belong to the
                // physical setup.
                target["top_z"] = setup["stock"]["max"][2].clone();
                let axis = axis_level(physical_setup, |point| {
                    to_chart.apply_point(PointIn::new(point)).into_inner()
                });
                target["floor_z"] = json!(axis.map_or(bottom, |axis| axis.max(bottom)));
                if axis.is_some() {
                    target["rotary_floor_z"] = target["floor_z"].clone();
                }
                if let Some(fields) = target.as_object_mut() {
                    fields.shift_remove("feature_floor_z");
                    fields.shift_remove("flat_floor_levels");
                    fields.shift_remove("hole_floor_levels");
                    fields.shift_remove("web_mm");
                }
            }
            OpKind::ParallelFinish
            | OpKind::GuidedFinish
            | OpKind::WaterlineFinish
            | OpKind::ScallopFinish => {
                target["top_z"] = setup["stock"]["max"][2].clone();
                target["floor_z"] = json!(bottom);
            }
            _ => {}
        }
    }
    Ok(Some(setup))
}

fn set_stock_height_levels(setup: &mut Value, blank: StockBlank, origin: Point3, axis: Unit3) {
    // Resolved heights reference the finite cylinder along the tool axis.
    // Strategies and clearance checks still receive the enclosing box.
    if matches!(blank, StockBlank::Cylinder { .. }) {
        setup[super::spec::heights::STOCK_LEVELS] = json!([
            -blank.support_from(origin, -axis),
            blank.support_from(origin, axis),
        ]);
    }
}

/// The height of a setup's rotary line along an index's tool axis, in the
/// index chart. None without a line.
fn axis_level(setup: &Value, to_chart: impl Fn(Point3) -> Point3) -> Option<f64> {
    let point: [f64; 3] = serde_json::from_value(setup["rotary_line"]["point"].clone()).ok()?;
    Some(to_chart(Point3::from_array(point)).z)
}

pub(crate) fn words(machine: &MachineModel, joints: Joints) -> Value {
    Value::Object(
        machine
            .rotaries()
            .iter()
            .map(|rotary| {
                (
                    rotary.name.as_str().to_ascii_uppercase(),
                    json!(joints[rotary.name.index()]),
                )
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use crate::engine::environment;
    use crate::engine::spec::heights::HeightFrame;
    use chipwise_geom::{Aabb3, Point3, Unit3};
    use chipwise_stockview::StockBlank;
    use serde_json::json;

    #[test]
    fn finite_cylinder_levels_include_end_faces_and_origin_offset() {
        let origin = Point3::new(6., 3., -5.);
        let blank = StockBlank::Cylinder {
            start: Point3::new(9., 1., -1.),
            end: Point3::new(9., 9., -1.),
            radius: 5.,
        };
        let enclosure = Aabb3 {
            min: Point3::new(-15., -20., -25.),
            max: Point3::new(15., 20., 25.),
        };
        for (axial, radial) in [(0.6, 0.8), (1., 1e-10), (1e-10, 1.)] {
            let axis = Unit3::new(Point3::new(0., axial, radial)).unwrap();
            let setup = json!({
                "origin_model": origin.to_array(),
                "rotation": [null, null, axis.get().to_array()],
                "stock": {"min": enclosure.min.to_array(), "max": enclosure.max.to_array()},
                "part_bounds": {"min": [0., 0., -1.], "max": [1., 1., 1.]},
            });
            let mut round = setup.clone();
            super::set_stock_height_levels(&mut round, blank, origin, axis);
            let frame = HeightFrame::from_setup(&round).unwrap();
            // Relative to origin the lower end centre is at Y-2 Z4,
            // the upper at Y6 Z4. A disk in XZ adds 5 * radial.
            assert!((frame.stock_bottom - (-2. * axial - radial)).abs() < 1e-12);
            assert!((frame.stock_top - (6. * axial + 9. * radial)).abs() < 1e-12);
            assert_eq!(round["stock"], setup["stock"]);

            let mut boxed = setup;
            super::set_stock_height_levels(&mut boxed, StockBlank::Box(enclosure), origin, axis);
            let frame = HeightFrame::from_setup(&boxed).unwrap();
            assert_eq!(frame.stock_bottom, -25.);
            assert_eq!(frame.stock_top, 25.);
        }
    }

    /// A side at A90 sees the bar's axis at the axis point's height along
    /// its own tool direction; with no rotary line there is no axis level,
    /// and indexed roughing keeps the part's bottom (#311).
    #[test]
    fn the_rotary_axis_level_is_read_in_the_index_chart() {
        let setup = serde_json::json!({"rotary_line":{"point":[0.0, 4.0, -13.0]}});
        // A90 about X: the chart's up is the part's -Y.
        let a90 = |p: Point3| Point3::new(p.x, p.z, -p.y);
        assert_eq!(super::axis_level(&setup, a90), Some(-4.0));
        assert_eq!(super::axis_level(&serde_json::json!({}), a90), None);
    }

    #[test]
    fn offline_rotary_profiles_keep_xyz_lowering_for_existing_jobs() {
        let pm728 = crate::catalogs::machine_profile("pm728vt").unwrap();
        assert!(!pm728.rotary_axes().is_empty());
        assert!(pm728.tcp.is_none());
        assert!(
            environment::machine_model(pm728)
                .unwrap()
                .rotaries()
                .is_empty()
        );
    }

    #[test]
    fn a_job_turns_a_rotary_without_tcp_only_when_an_operation_asks() {
        let mut job = crate::Job {
            machine: "pm728vt".into(),
            ..crate::Job::default()
        };
        job.operations
            .push(crate::Operation::new(crate::spec::OpKind::Roughing));
        let plain = crate::catalogs::job_machine_model(&job).unwrap();
        assert!(plain.rotaries().is_empty());
        job.operations[0].orientation = Some(crate::Orientation::Rotary {
            a: Some(90.0),
            b: None,
            c: None,
        });
        let turning = crate::catalogs::job_machine_model(&job).unwrap();
        assert_eq!(turning.rotaries().len(), 1);
        assert!(!turning.has_tcp());
        // Previews and suggestions see the rotary before any operation uses it.
        job.operations.clear();
        let preview = crate::catalogs::job_rotary_model(&job).unwrap();
        assert_eq!(preview.rotaries().len(), 1);
        // A TCP profile is the same model either way.
        job.machine = "xyza-table-tcp".into();
        assert!(crate::catalogs::job_rotary_model(&job).unwrap().has_tcp());
    }
}
