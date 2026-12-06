//! Stickout as a collision response: lift the holder or spindle nose over
//! what it hit by lengthening an automatically sized tool.

use chipwise_camcore::pipeline::PlanError;
use chipwise_cutter::{Assembly, ComponentKind};
use chipwise_geom::Unit3;
use serde_json::{Value, json};

use crate::{
    Operation,
    engine::{NextPlanError, PlannedOperation, environment},
    job::CutContext,
};

/// Clearance in mm between a lifted component and the point it hit.
const MARGIN_MM: f64 = 1.0;

/// The stickout that lifts the blocking non-cutting component above the
/// obstacle witness of a refused pose, or `None` when lengthening the tool
/// cannot help: no witness, a cutting or shank contact, or a component
/// already above the witness.
///
/// The witness is the point on the obstacle, measured along the tool axis
/// from the programmed tip. A longer tool can still meet something else; the
/// caller plans again and may repeat.
pub(crate) fn clearing_stickout(
    error: &PlanError,
    assembly: &Assembly,
    axis: Unit3,
    stickout: f64,
) -> Option<f64> {
    let contact = error.assembly_contact.as_deref()?;
    if !matches!(
        contact.tool_component,
        ComponentKind::Holder | ComponentKind::SpindleNose
    ) {
        return None;
    }
    let tip = error.location?;
    let height = (contact.witness_part_point - tip).dot(axis.get());
    let bottom = assembly
        .components()
        .iter()
        .find(|component| component.kind == contact.tool_component)?
        .segments
        .first()?
        .start()
        .z;
    let raise = height + MARGIN_MM - bottom;
    (raise > 0.0 && height.is_finite()).then_some(stickout + raise)
}

/// How a longer tool would answer a holder or spindle nose contact.
pub(crate) enum Lengthen {
    /// The operation with cutting data recalculated at the clearing stickout.
    Operation(Box<Operation>),
    /// The stickout that would clear exceeds what the tool or job allows.
    Short {
        /// Stickout in mm that would lift the component clear.
        wanted: f64,
        /// Longest stickout in mm the tool and job allow.
        limit: f64,
    },
}

impl Lengthen {
    /// A sentence for the refusal when the tool is too short.
    pub(crate) fn shortfall(&self) -> Option<String> {
        match self {
            Self::Short { wanted, limit } => Some(format!(
                "A stickout of {wanted:.1} mm would lift it clear; this tool allows {limit:.1} mm."
            )),
            Self::Operation(_) => None,
        }
    }
}

/// The operation with its cutting data recalculated at the stickout that
/// lifts the blocking holder or spindle nose clear, when the refusal is such
/// a contact and the stickout was sized automatically. A user stickout is
/// never changed.
pub(crate) fn lengthened_operation(
    result: &Result<PlannedOperation, NextPlanError>,
    operation: &Operation,
    target: &Value,
    cutting: &CutContext<'_>,
    library: &Value,
    machine: &str,
    setup: &Value,
) -> Option<Lengthen> {
    // A path kept around its collisions still gets a chance to clear them.
    let source = match result {
        Err(NextPlanError::Pipeline { source, .. }) => source.as_ref(),
        Ok(planned) => planned.collision_refusal.as_deref()?,
        Err(_) => return None,
    };
    if operation.overrides.contains_key("stickout_mm") {
        return None;
    }
    let cut = operation.calculated.as_ref()?;
    let tool_id = cut["tool"].as_str()?;
    let current = cut["stickout_mm"].as_f64()?;
    let (_, axis) = environment::operation_frame(setup).ok()?;
    let tools = environment::import_library(library).ok()?;
    let tool = environment::tool_definition(&tools, operation, tool_id).ok()?;
    let model = crate::catalogs::machine_model(machine).ok()?;
    let assembly = environment::assembly_for_machine(&tools, &tool, &model).ok()?;
    // Whole tenths keep the posted length readable.
    let wanted = (clearing_stickout(source, &assembly, axis, current)? * 10.0).ceil() / 10.0;
    let available = library["tools"]
        .as_array()?
        .iter()
        .find(|row| row["id"] == tool_id)?["stickout"]
        .as_f64()?;
    let limit = cutting.stickout_cap.unwrap_or(available).min(available);
    if wanted > limit {
        return Some(Lengthen::Short { wanted, limit });
    }
    let mut lengthened = operation.clone();
    lengthened
        .overrides
        .insert("stickout_mm".into(), json!(wanted));
    cutting.update_operation(&mut lengthened, target);
    lengthened.overrides.remove("stickout_mm");
    let cut = lengthened.calculated.as_mut()?;
    if cut["tool"] != tool_id || cut["stickout_mm"].as_f64() != Some(wanted) {
        return None;
    }
    cut["sources"]["stickout_mm"] = json!("clearance");
    let component = match source.assembly_contact.as_deref()?.tool_component {
        ComponentKind::SpindleNose => "spindle nose",
        _ => "holder",
    };
    cut["stickout_reason"] = json!({
        "fromMm": current,
        "toMm": wanted,
        "text": format!(
            "Stickout lengthened from {current:.1} to {wanted:.1} mm so the {component} clears {}.",
            source.assembly_contact.as_deref()?.obstacle_name
        ),
    });
    Some(Lengthen::Operation(Box::new(lengthened)))
}

#[cfg(test)]
mod tests {
    use chipwise_camcore::pipeline::{PlanErrorKind, Stage};
    use chipwise_contact::{Contact, ObstacleKind};
    use chipwise_cutter::{AssemblyGeometry, Cutter, CutterShape, SegmentRole};
    use chipwise_geom::Point3;
    use chipwise_toolpath::OpId;

    use super::*;

    fn assembly(stickout: f64) -> Assembly {
        serde_json::from_value(serde_json::json!({
            "cutter": Cutter::new(CutterShape::Flat { diameter: 10.0 }, 20.0).unwrap(),
            "geometry": AssemblyGeometry {
                stickout,
                shank_diameter: 10.0,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            "holder": {"id":"h", "name":"Holder", "segments":[
                {"lower_diameter": 32.0, "upper_diameter": 32.0, "height": 35.0}
            ]}
        }))
        .unwrap()
    }

    fn refusal(component: ComponentKind, witness_height: f64) -> PlanError {
        let mut error = PlanError::new(
            &OpId("op".into()),
            Stage::Clearance,
            Some(Point3::new(5.0, 0.0, -10.0)),
            PlanErrorKind::CollisionUnresolved,
            "The tool assembly cannot clear target.",
        );
        error.assembly_contact = Some(Box::new(Contact {
            obstacle_name: "clamp".into(),
            obstacle_kind: ObstacleKind::Fixture,
            tool_component: component,
            surface_class: SegmentRole::NonCutting,
            witness_part_point: Point3::new(20.0, 0.0, -10.0 + witness_height),
            witness_tool_point: Point3::new(20.0, 0.0, -10.0 + witness_height),
            face_id: None,
            distance: -0.5,
            margin: -0.5,
            buried: false,
        }));
        error
    }

    #[test]
    fn a_holder_hit_lifts_the_holder_face_over_the_witness() {
        let tool = assembly(25.0);
        let error = refusal(ComponentKind::Holder, 31.0);
        let lengthened = clearing_stickout(&error, &tool, Unit3::Z, 25.0).unwrap();
        assert!(
            (lengthened - (31.0 + MARGIN_MM)).abs() < 1e-9,
            "{lengthened}"
        );
        // The lifted holder face clears the witness.
        let lifted = assembly(lengthened);
        let face = lifted
            .components()
            .iter()
            .find(|c| c.kind == ComponentKind::Holder)
            .unwrap()
            .segments[0]
            .start()
            .z;
        assert!(face >= 31.0 + MARGIN_MM - 1e-9);
    }

    #[test]
    fn lengthening_does_not_answer_a_cutter_or_shank_contact() {
        let tool = assembly(25.0);
        for component in [ComponentKind::Cutter, ComponentKind::Shank] {
            assert!(clearing_stickout(&refusal(component, 22.0), &tool, Unit3::Z, 25.0).is_none());
        }
        // A holder already above the witness has nothing to gain.
        assert!(
            clearing_stickout(&refusal(ComponentKind::Holder, 10.0), &tool, Unit3::Z, 25.0)
                .is_none()
        );
    }
}
