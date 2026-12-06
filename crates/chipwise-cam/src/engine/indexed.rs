//! Resolve an operation's planning coordinates independently of the physical mount.

use chipwise_geom::{Point3, PointIn, Unit3};
use chipwise_kinematics::{Joints, MachineModel, Setup};
use chipwise_ops_rotary::indexed::{self, Index};
use serde_json::{Value, json};

use super::{ChainGeometry, NextPlanError, environment, input_error};
use crate::{Bounds, Job, Operation, Orientation, Part, Planned, plan};

pub(crate) fn resolve(
    machine: &MachineModel,
    mount: &Setup,
    operation: &Operation,
    near: Joints,
) -> Result<Index, NextPlanError> {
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
        let machine = crate::catalogs::rotary_machine_model(&self.job.machine)?;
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
        let current = if operation.readouts["rotaryIndex"].is_object() {
            operation.readouts["rotaryIndex"].clone()
        } else {
            resolve(operation.orientation)
                .ok()
                .map_or(Value::Null, |index| words(&machine, index.joints))
        };
        Ok(json!({
            "orientation": orientation, "axis": axis.get().to_array(),
            "nearestAxis": index.axis.get().to_array(), "angles": words(&machine, index.joints),
            "previousAngles": current, "inTravel": codes.is_empty(), "errorDeg": error, "codes": codes,
        }))
    }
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
        .get("compensation")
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
    let to_chart = index.frame.inverse();
    let (bottom, top) =
        env.part
            .vertices()
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(bottom, top), &p| {
                let z = to_chart.apply_point(PointIn::new(p)).into_inner().z;
                (bottom.min(z), top.max(z))
            });
    setup["part_bounds"]["min"][2] = json!(bottom);
    setup["part_bounds"]["max"][2] = json!(top);
    // Geometry authored in the index chart, by a user or by the default plan.
    let direct = target["index_chart"] == true
        || operation.geometry.is_some()
            && operation.targets.is_none()
            && operation
                .geometry
                .as_ref()
                .is_some_and(|geometry| geometry.get("template").is_none());
    if matches!(
        operation.kind.as_str(),
        "spot_drill"
            | "drilling"
            | "reaming"
            | "tapping"
            | "counterbore"
            | "bore"
            | "spot"
            | "holes"
            | "tap"
    ) && (!direct
        || operation
            .overrides
            .contains_key(crate::operation_targets::WORKBENCH_TARGETS))
    {
        return Err(invalid(
            "Supply authored hole geometry in the indexed chart for this selection".into(),
        ));
    }
    if !direct {
        match operation.kind.as_str() {
            "facing" => {
                target["floor_z"] = json!(top);
                target["target_faces"] = json!([]);
            }
            "outside_profile" => {
                if operation.targets.is_some()
                    || operation.geometry.is_some()
                    || operation
                        .overrides
                        .contains_key(crate::operation_targets::WORKBENCH_TARGETS)
                {
                    return Err(invalid(
                        "Supply an authored contour in the indexed chart for this selection".into(),
                    ));
                }
                let floor = operation
                    .overrides
                    .get("floor_z_mm")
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
                // part. Recognized levels belong to the physical setup.
                target["top_z"] = setup["stock"]["max"][2].clone();
                target["floor_z"] = json!(bottom);
                if let Some(fields) = target.as_object_mut() {
                    fields.shift_remove("feature_floor_z");
                    fields.shift_remove("flat_floor_levels");
                    fields.shift_remove("web_mm");
                }
            }
            "parallel_finish" | "waterline_finish" | "scallop_finish" => {
                target["top_z"] = setup["stock"]["max"][2].clone();
                target["floor_z"] = json!(bottom);
            }
            _ => {}
        }
    }
    Ok(Some(setup))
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
        job.operations.push(crate::Operation::default());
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
        let preview = crate::catalogs::rotary_machine_model("pm728vt").unwrap();
        assert_eq!(preview.rotaries().len(), 1);
        // A TCP profile is the same model either way.
        assert!(
            crate::catalogs::rotary_machine_model("xyza-table")
                .unwrap()
                .has_tcp()
        );
    }
}
