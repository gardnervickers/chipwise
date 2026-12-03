use chipwise_camcore::pipeline::{FinishStockLimit, PlanErrorKind};
use chipwise_contact::ObstacleKind;
use chipwise_cutter::ComponentKind;
use chipwise_ops_rotary::indexed::IndexError;
use serde_json::{Value, json};

use super::NextPlanError;
use crate::plan::setup_transform;

impl NextPlanError {
    pub(crate) fn diagnostic(&self, setup: &Value) -> Value {
        let (code, stage, detail, point) = match self {
            Self::Pipeline {
                source,
                message: display,
                ..
            } => {
                let message = source.message.as_str();
                let (code, detail) = match &source.kind {
                    _ if message.contains("exceeds the planning boundary budget of ") => (
                        "stock_too_large",
                        "The remaining stock is too large to check at this tolerance.".into(),
                    ),
                    PlanErrorKind::NoAdmissibleEntry | PlanErrorKind::CollisionUnresolved
                        if message.starts_with("Wear compensation needs a checked linear lead") =>
                    {
                        ("wear_lead", message.to_owned())
                    }
                    PlanErrorKind::NoAdmissibleEntry => {
                        let detail = message
                            .split_once(" Incoming stock stands ")
                            .map(|(_, height)| format!("Incoming stock stands {height}"))
                            .unwrap_or_default();
                        ("entry_blocked", detail)
                    }
                    PlanErrorKind::CollisionUnresolved
                        if message == "The tool assembly cannot clear target." =>
                    {
                        let detail = source.assembly_contact.as_deref().map_or_else(
                            || "The tool assembly could not be certified clear of the retained part at this point.".into(),
                            |hit| {
                                let component = match hit.tool_component {
                                    ComponentKind::Cutter => "cutter body",
                                    ComponentKind::Neck => "tool neck",
                                    ComponentKind::Shank => "tool shank",
                                    ComponentKind::Holder => "tool holder",
                                    ComponentKind::SpindleNose => "spindle nose",
                                };
                                if hit.distance <= 0.0 {
                                    format!(
                                        "The {component} contacts the retained part at this point."
                                    )
                                } else {
                                    format!(
                                        "The {component} falls short of the required clearance from the retained part."
                                    )
                                }
                            },
                        );
                        ("tool_clearance", detail)
                    }
                    PlanErrorKind::ExcessFinishStock => ("finish_stock", display.clone()),
                    PlanErrorKind::HoldingTabPlacement => ("tab_placement", message.to_owned()),
                    PlanErrorKind::StockSectionLimit => ("stock_section_limit", message.to_owned()),
                    PlanErrorKind::RegionEmpty
                        if message.starts_with("No part of the selected wall is reachable") =>
                    {
                        ("wall_corner_fit", message.to_owned())
                    }
                    PlanErrorKind::RegionEmpty | PlanErrorKind::NoMaterialRemaining
                        if message
                            != "No continuous cutting motion remains in the selected region." =>
                    {
                        ("empty_region", message.to_owned())
                    }
                    PlanErrorKind::UnreachableOrientation { error_rad } => (
                        "unreachable",
                        format!(
                            "The nearest tool axis is {:.2}° away.",
                            error_rad.to_degrees()
                        ),
                    ),
                    _ => ("unspecified", String::new()),
                };
                (
                    code,
                    format!("{:?}", source.stage),
                    detail,
                    source.location.map(|p| p.to_array()),
                )
            }
            Self::Index { source, .. } => {
                let (code, detail) = match source.as_ref() {
                    IndexError::Unreachable { error_rad, .. } => (
                        "unreachable",
                        format!(
                            "The nearest tool axis is {:.2}° away.",
                            error_rad.to_degrees()
                        ),
                    ),
                    _ => ("unspecified", String::new()),
                };
                (code, "Orientation".into(), detail, None)
            }
            Self::BreakthroughFixture {
                fixture, location, ..
            } => (
                "breakthrough_fixture",
                "Linking".into(),
                format!("The drill breakthrough contacts fixture {fixture}."),
                Some(*location),
            ),
            Self::HoldingTabs { message, .. } => {
                ("tab_setup", "Holding tabs".into(), message.clone(), None)
            }
            Self::Strategy {
                stage, location, ..
            } => ("unspecified", stage.clone(), String::new(), *location),
            Self::ToolAssembly { .. } => (
                "tool_assembly_conflict",
                "Tool assembly".into(),
                self.to_string(),
                None,
            ),
            _ => ("unspecified", "Setup".into(), String::new(), None),
        };
        let mut diagnostic = json!({"code":code, "stage":stage, "detail":detail});
        if let Self::Pipeline { source, .. } = self
            && let Some(limit) = source.finish_stock_limit
        {
            diagnostic["finishStockLimit"] = json!(match limit {
                FinishStockLimit::Depth => "depth",
                FinishStockLimit::Width => "width",
            });
        }
        if matches!(
            self,
            Self::Pipeline {
                linear_lead_proven: true,
                ..
            }
        ) {
            diagnostic["linearLeadProven"] = json!(true);
        }
        if let Self::BreakthroughFixture {
            raise_mm,
            depth_limit_z_mm,
            ..
        } = self
        {
            diagnostic["raiseMm"] = json!(raise_mm);
            diagnostic["depthLimitZ"] = json!(depth_limit_z_mm);
        }
        if let Some(point) = point
            && let Ok(transform) = setup_transform(setup)
        {
            diagnostic["at"] = json!({"frame":"setup", "xyz":transform(point)});
            if let Self::Pipeline { source, .. } = self
                && let Some(hit) = source.assembly_contact.as_deref()
                && hit.obstacle_kind == ObstacleKind::Part
            {
                diagnostic["contactAt"] =
                    json!({"frame":"setup", "xyz":transform(hit.witness_part_point.to_array())});
                diagnostic["component"] = json!(hit.tool_component);
                diagnostic["penetrationMm"] = json!((-hit.distance).max(0.0));
            }
        }
        diagnostic
    }
}

pub(crate) fn stock_diagnostic(reason: &str) -> Value {
    let size_limit = reason.contains("Stock resolution exceeds the simulator grid budget")
        || reason.contains(" cells per axis budget")
        || reason.contains(" byte dexel archive budget")
        || reason.contains("exceeds the planning budget of ") && reason.contains(" dexel rays");
    if size_limit {
        json!({"code":"stock_too_large", "stage":"Stock", "detail":"The stock is too large to check at this tolerance."})
    } else {
        json!({"code":"unspecified", "stage":"Stock", "detail":""})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_uses_the_physical_setup_origin_and_rotation() {
        let setup = json!({"origin_model":[10.,20.,30.],"rotation":[[1,0,0],[0,0,1],[0,-1,0]]});
        let failure = NextPlanError::Strategy {
            operation: "contour".into(),
            stage: "Contour setup".into(),
            location: Some([11., 24., 32.]),
            message: "Cannot plan here".into(),
        };
        assert_eq!(
            failure.diagnostic(&setup)["at"],
            json!({"frame":"setup","xyz":[1.,2.,-4.]})
        );
    }
}
