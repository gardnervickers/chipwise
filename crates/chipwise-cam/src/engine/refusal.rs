use chipwise_camcore::link::LeadObstacle;
use chipwise_camcore::pipeline::{
    EntryBlock, LinkRefusal, PlanErrorKind, PoseHitKind, StockMotionFailure,
};
use chipwise_contact::ObstacleKind;
use chipwise_cutter::ComponentKind;
use chipwise_ops_rotary::indexed::IndexError;
use serde_json::{Value, json};

use super::NextPlanError;
use crate::plan::setup_transform;

impl NextPlanError {
    /// Structured planning evidence before workbench wording or frame conversion.
    pub(crate) fn finding(&self) -> chipwise_finding::Finding {
        use chipwise_finding::{At, Body, Class, Code, Finding, Frame, Severity};
        let (code, class) = match self {
            Self::Pipeline { source, .. } => return source.finding(),
            Self::Stock { operation, refusal } => {
                return Finding {
                    op: Some(operation.clone()),
                    ..refusal.as_ref().clone()
                };
            }
            Self::OperationNotFound { .. } => ("operation_not_found", Class::Unsupported),
            Self::UnsupportedKind { .. } => ("no_strategy", Class::Unsupported),
            Self::NoTool { .. } => ("no_tool", Class::Unsupported),
            Self::Input { .. } => ("invalid_input", Class::Unsupported),
            Self::ToolAssembly { .. } => ("tool_assembly_conflict", Class::Unsupported),
            Self::NoRest { .. } => ("no_rest", Class::Skipped),
            Self::NoAdaptiveCuts { .. } => ("adaptive_stock_left", Class::Skipped),
            Self::Index { .. } => ("index", Class::Unreachable),
            Self::BreakthroughFixture { .. } => ("breakthrough_fixture", Class::Collision),
            Self::HoldingTabs { .. } => ("tab_setup", Class::Unsupported),
            Self::Strategy { .. } => ("strategy", Class::Unsupported),
        };
        let mut finding = Finding::new(Code::scoped("plan", code), class, Severity::Error);
        let point = match self {
            Self::BreakthroughFixture {
                fixture, location, ..
            } => {
                finding.body = Some(Body::Fixture(fixture.clone()));
                Some(*location)
            }
            Self::Strategy { location, .. } => *location,
            Self::NoAdaptiveCuts { gaps, .. } => {
                super::adaptive_gap::largest(gaps).and_then(|gap| gap.location())
            }
            _ => None,
        };
        finding.at = point.map(|xyz| At {
            frame: Frame::Part,
            xyz,
        });
        finding.detail = Some(self.to_string());
        finding
    }

    /// Common finishing advice, separate from any strategy-specific adjustment.
    pub(super) fn entry_detail(link: Option<LinkRefusal>) -> Option<(String, bool)> {
        let LinkRefusal::Entry {
            block,
            stock_above_tip_mm,
        } = link?
        else {
            return None;
        };
        let mut detail =
            block.map_or_else(String::new, |cause| format!(" {}", cause.explanation()));
        if let Some(height) = stock_above_tip_mm {
            detail.push_str(&format!(
                " Incoming stock stands {height:.1} mm above the tool tip at this entry point."
            ));
        }
        Some((detail, block.is_some()))
    }

    /// Whether the operation could cut none of the stock it was aimed at,
    /// which leaves that stock standing rather than making the job wrong.
    pub(crate) fn leaves_stock(&self) -> bool {
        matches!(self, Self::NoAdaptiveCuts { .. })
            || matches!(self, Self::Pipeline { source, .. } if matches!(
                source.kind,
                PlanErrorKind::RoughingKeepOutsCoverStock
                    | PlanErrorKind::PickedRoughingFloorUnreachable
            ))
    }

    /// Whether linking left out every piece of a pencil or rest finish,
    /// which cuts nothing rather than making the job wrong.
    pub(crate) fn left_out_every_piece(&self) -> bool {
        matches!(self, Self::Pipeline { source, .. } if !source.left_out.is_empty())
    }

    pub(crate) fn diagnostic(&self, setup: &Value) -> Value {
        let (code, stage, detail, point) = match self {
            Self::Pipeline {
                source,
                message: display,
                ..
            } => {
                let message = source.message.as_str();
                let (code, detail) = match &source.kind {
                    _ if source.boundary_budget().is_some() => (
                        "stock_too_large",
                        "The remaining stock is too large to check at this tolerance.".into(),
                    ),
                    PlanErrorKind::ExcessFinishStock => ("finish_stock", display.clone()),
                    PlanErrorKind::FinishStockUnresolved => {
                        ("finish_stock_unresolved", display.clone())
                    }
                    _ if matches!(
                        source.link_refusal,
                        Some(LinkRefusal::WearLeadIn | LinkRefusal::WearLeadOut)
                    ) =>
                    {
                        ("wear_lead", message.to_owned())
                    }
                    PlanErrorKind::NoAdmissibleEntry => {
                        let detail = match source.link_refusal {
                            Some(LinkRefusal::Entry {
                                stock_above_tip_mm: Some(height),
                                ..
                            }) => format!(
                                "Incoming stock stands {height:.1} mm above the tool tip at this entry point."
                            ),
                            // Patterns can refuse an authored entry before the
                            // general linker runs. Preserve their operator advice.
                            None if source.stage == chipwise_camcore::pipeline::Stage::Pattern => {
                                message.to_owned()
                            }
                            _ => String::new(),
                        };
                        ("entry_blocked", detail)
                    }
                    PlanErrorKind::CollisionUnresolved if source.pose_hit.is_some() => {
                        let hit = source.pose_hit.as_deref().expect("checked");
                        match hit.kind {
                            PoseHitKind::Travel => (
                                "machine_travel",
                                format!("The {} would leave its travel at this point.", hit.first),
                            ),
                            _ if hit.unresolved => (
                                "machine_clearance",
                                format!(
                                    "The {} could not be certified clear of the {} at this point.",
                                    machine_name(&hit.first),
                                    machine_name(&hit.second)
                                ),
                            ),
                            _ => (
                                "machine_collision",
                                format!(
                                    "The {} would hit the {} at this point.",
                                    machine_name(&hit.first),
                                    machine_name(&hit.second)
                                ),
                            ),
                        }
                    }
                    PlanErrorKind::CollisionUnresolved
                    | PlanErrorKind::HoleFixtureCollision { .. } => {
                        match source.assembly_contact.as_deref() {
                            Some(hit) if hit.obstacle_kind == ObstacleKind::Fixture => (
                                "fixture_clearance",
                                format!(
                                    "The {} {} {} at this point.",
                                    component_name(hit.tool_component),
                                    if hit.distance <= 0.0 {
                                        "contacts"
                                    } else {
                                        "falls short of the required clearance from"
                                    },
                                    crate::fixtures::description(setup, &hit.obstacle_name)
                                ),
                            ),
                            Some(hit) if hit.obstacle_kind == ObstacleKind::Part => {
                                let component = component_name(hit.tool_component);
                                let detail = if hit.distance <= 0.0 {
                                    format!(
                                        "The {component} contacts the retained part at this point."
                                    )
                                } else {
                                    format!(
                                        "The {component} falls short of the required clearance from the retained part."
                                    )
                                };
                                ("tool_clearance", detail)
                            }
                            None if matches!(
                                source.link_refusal,
                                Some(
                                    LinkRefusal::CutStockClearance
                                        | LinkRefusal::StockMotion { .. }
                                )
                            ) =>
                            {
                                ("stock_clearance", message.to_owned())
                            }
                            _ => ("unspecified", String::new()),
                        }
                    }
                    PlanErrorKind::HolePartCollision => ("hole_part_collision", message.to_owned()),
                    PlanErrorKind::AxisPolicyConflict => {
                        ("axis_policy_conflict", message.to_owned())
                    }
                    PlanErrorKind::UnsupportedChart => ("unsupported_chart", message.to_owned()),
                    PlanErrorKind::ThreadPilotMissing => {
                        ("thread_pilot_missing", message.to_owned())
                    }
                    PlanErrorKind::HoldingTabPlacement => ("tab_placement", message.to_owned()),
                    PlanErrorKind::StockSectionLimit => ("stock_section_limit", message.to_owned()),
                    PlanErrorKind::RoughingKeepOutsCoverStock => {
                        ("roughing_keep_outs_cover_stock", message.to_owned())
                    }
                    PlanErrorKind::PickedRoughingFloorUnreachable => {
                        ("picked_roughing_floor_unreachable", message.to_owned())
                    }
                    PlanErrorKind::InsufficientFluteLength => ("flute_length", message.to_owned()),
                    PlanErrorKind::CutterTooLarge => ("cutter_too_large", message.to_owned()),
                    PlanErrorKind::MotionRemoved => ("motion_removed", message.to_owned()),
                    PlanErrorKind::RegionEmpty | PlanErrorKind::NoMaterialRemaining => {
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
                format!(
                    "The drill breakthrough contacts {}.",
                    crate::fixtures::description(setup, fixture)
                ),
                Some(*location),
            ),
            Self::HoldingTabs { message, .. } => {
                ("tab_setup", "Holding tabs".into(), message.clone(), None)
            }
            Self::NoAdaptiveCuts { gaps, .. } => (
                "adaptive_stock_left",
                "Pattern".into(),
                self.to_string(),
                super::adaptive_gap::largest(gaps).and_then(|gap| gap.location()),
            ),
            Self::Strategy {
                stage, location, ..
            } => ("unspecified", stage.clone(), String::new(), *location),
            Self::NoTool { message, .. } => ("no_tool", "Selection".into(), message.clone(), None),
            Self::ToolAssembly { .. } => (
                "tool_assembly_conflict",
                "Tool assembly".into(),
                self.to_string(),
                None,
            ),
            Self::Stock { refusal, .. } => {
                let (code, detail) = if refusal.code == chipwise_finding::code::STOCK_TOO_LARGE {
                    ("stock_too_large", refusal.text())
                } else if stock_boundary_unit(refusal).is_some() {
                    (
                        "stock_too_large",
                        "The stock is too large to check at this tolerance.".into(),
                    )
                } else {
                    ("unspecified", String::new())
                };
                (code, "Stock".into(), detail, None)
            }
            _ => ("unspecified", "Setup".into(), String::new(), None),
        };
        let mut diagnostic = json!({"code":code, "stage":stage, "detail":detail});
        if let Self::Stock { refusal, .. } = self
            && let (Some(unit), Some(limit)) = (stock_boundary_unit(refusal), refusal.limit)
        {
            diagnostic["boundaryBudget"] = json!({"unit":unit, "limit":limit as usize});
        }
        if let Self::Pipeline { source, .. } = self
            && let Some(stock) = source.finish_stock
        {
            diagnostic["finishStockLimit"] = json!(stock.dimension.as_str());
            if let chipwise_camcore::pipeline::FinishStockLimit::EquivalentWidth {
                contact_rad,
                checked_angle_rad,
                sample_height_mm,
            } = stock.dimension
            {
                diagnostic["flankContactDegrees"] = json!(contact_rad.to_degrees());
                diagnostic["flankContactLimitDegrees"] = json!(checked_angle_rad.to_degrees());
                diagnostic["flankSampleHeightMm"] = json!(sample_height_mm);
                if let Some(derived) = stock.observed_mm {
                    diagnostic["equivalentSideWidthMm"] = json!(derived);
                }
            } else if let Some(observed) = stock.observed_mm {
                diagnostic["finishStockObservedMm"] = json!(observed);
            }
            diagnostic["finishStockLimitMm"] = json!(stock.configured_limit_mm);
            diagnostic["finishStockCheckedLimitMm"] = json!(stock.checked_limit_mm);
            if let Some(height) = stock.stock_above_tip_mm {
                diagnostic["stockAboveTipMm"] = json!(height);
            }
        }
        if let Self::Pipeline {
            source,
            linear_lead_proven,
            ..
        } = self
        {
            match source.link_refusal {
                Some(LinkRefusal::WearLeadIn) => {
                    diagnostic["leadSide"] = json!("in");
                    if *linear_lead_proven {
                        diagnostic["linearLeadProven"] = json!(true);
                    }
                }
                Some(LinkRefusal::WearLeadOut) => diagnostic["leadSide"] = json!("out"),
                Some(LinkRefusal::Entry {
                    block,
                    stock_above_tip_mm,
                }) => {
                    if let Some(block) = block {
                        let reason = match block {
                            EntryBlock::Boundary => "boundary",
                            EntryBlock::Holder => "holder",
                            EntryBlock::Withdrawal { clearance_mm } => {
                                diagnostic["requiredClearanceMm"] = json!(clearance_mm);
                                "withdrawal"
                            }
                        };
                        diagnostic["entryBlock"] = json!(reason);
                    }
                    if let Some(height) = stock_above_tip_mm {
                        diagnostic["stockAboveTipMm"] = json!(height);
                    }
                }
                Some(LinkRefusal::StockMotion { leg, failure }) => {
                    if let Some((span, item)) = leg {
                        diagnostic["stockSpan"] = json!(span);
                        diagnostic["stockItem"] = json!(item);
                    }
                    let component = match failure {
                        StockMotionFailure::Contact { component, .. } => {
                            diagnostic["stockOutcome"] = json!("contact");
                            Some(component)
                        }
                        StockMotionFailure::Unresolved { component, reason } => {
                            use chipwise_stockview::proof::Reason;
                            diagnostic["stockOutcome"] = json!("unresolved");
                            diagnostic["stockReason"] = json!(match reason {
                                Reason::History => "history",
                                Reason::Unsupported => "unsupported",
                                Reason::Boundary => "boundary",
                                Reason::Contact => "contact",
                                Reason::Numeric => "numeric",
                                Reason::Precision => "precision",
                                Reason::Work => "work",
                                Reason::Memory => "memory",
                            });
                            component
                        }
                    };
                    if let Some(part) = component {
                        diagnostic["stockComponent"] = json!(part);
                    }
                }
                Some(
                    LinkRefusal::CutStockClearance
                    | LinkRefusal::AvoidZone
                    | LinkRefusal::FinalRetract,
                )
                | None => {}
            }
        }
        if let Self::Pipeline { source, .. } = self
            && let Some(budget) = source.boundary_budget()
        {
            diagnostic["boundaryBudget"] = json!({"unit":budget.unit(), "limit":budget.limit()});
        }
        if let Self::BreakthroughFixture {
            fixture,
            raise_mm,
            depth_limit_z_mm,
            ..
        } = self
        {
            diagnostic["fixture"] = json!(fixture);
            diagnostic["raiseMm"] = json!(raise_mm);
            diagnostic["depthLimitZ"] = json!(depth_limit_z_mm);
        }
        if let Some(point) = point
            && let Ok(transform) = setup_transform(setup)
        {
            diagnostic["at"] = json!({"frame":"setup", "xyz":transform(point)});
            if let Self::Pipeline { source, .. } = self
                && let Some(attempt) = source.entry_attempt.as_deref()
                && let Ok((frame, _)) = super::environment::operation_frame(setup)
            {
                let tip = transform(attempt.pose.tip.to_array());
                let axis = frame
                    .inverse()
                    .apply_unit(chipwise_geom::UnitIn::new(attempt.pose.axis))
                    .into_inner();
                let mut entry = json!({
                    "frame":"setup",
                    "tip": tip,
                    "axis": axis.get().to_array(),
                    "revolved": {
                        "profile": attempt.assembly.profile(),
                        "components": attempt.assembly.segment_components().collect::<Vec<_>>(),
                    },
                });
                if let Some(points) = attempt.descent {
                    entry["points"] = json!(points.map(|p| transform(p.to_array())));
                }
                match attempt.obstacle {
                    Some(LeadObstacle::Stock) => entry["obstacle"] = json!("stock"),
                    Some(LeadObstacle::Part) => entry["obstacle"] = json!("part"),
                    Some(LeadObstacle::Workholding) => entry["obstacle"] = json!("fixture"),
                    Some(LeadObstacle::AvoidZone) => entry["obstacle"] = json!("keepout"),
                    _ => {}
                }
                if let Some(point) = attempt.gouge_at {
                    diagnostic["contactAt"] =
                        json!({"frame":"setup", "xyz":transform(point.to_array())});
                    diagnostic["component"] = json!(ComponentKind::Cutter);
                }
                if let Some(hit) = source.assembly_contact.as_deref() {
                    match hit.obstacle_kind {
                        ObstacleKind::Part => entry["obstacle"] = json!("part"),
                        ObstacleKind::Fixture => entry["obstacle"] = json!("fixture"),
                        _ => {}
                    }
                }
                diagnostic["entryAttempt"] = entry;
            }
            if let Self::Pipeline { source, .. } = self
                && let Some(hit) = source.pose_hit.as_deref()
            {
                diagnostic["bodies"] = json!([machine_name(&hit.first), machine_name(&hit.second)]);
            }
            if let Self::Pipeline { source, .. } = self
                && let Some(hit) = source.assembly_contact.as_deref()
                && matches!(
                    hit.obstacle_kind,
                    ObstacleKind::Part | ObstacleKind::Fixture
                )
            {
                diagnostic["contactAt"] =
                    json!({"frame":"setup", "xyz":transform(hit.witness_part_point.to_array())});
                diagnostic["component"] = json!(hit.tool_component);
                diagnostic["signedDistanceMm"] = json!(hit.distance);
                if let Some(required) = hit.required_clearance_mm() {
                    diagnostic["requiredClearanceMm"] = json!(required);
                }
                diagnostic["penetrationMm"] = json!((-hit.distance).max(0.0));
                if hit.obstacle_kind == ObstacleKind::Fixture {
                    diagnostic["fixture"] = json!(hit.obstacle_name);
                }
            }
        }
        if let Some(label) = diagnostic["fixture"]
            .as_str()
            .and_then(|id| crate::fixtures::label(setup, id))
        {
            diagnostic["fixtureLabel"] = json!(label);
        }
        diagnostic
    }

    /// The refusal as the user reads it, with a linker location in setup
    /// coordinates instead of model coordinates.
    pub(crate) fn reason(&self, setup: &Value) -> String {
        if let Self::BreakthroughFixture {
            operation, fixture, ..
        } = self
        {
            return format!(
                "{operation} (Linking): The drill breakthrough contacts {}.",
                crate::fixtures::description(setup, fixture)
            );
        }
        if let Self::Pipeline { source, .. } = self
            && source.kind == PlanErrorKind::ThreadPilotMissing
            && let Some(location) = source.location
            && let Ok(transform) = setup_transform(setup)
        {
            let [x, y, z] = transform(location.to_array());
            return format!(
                "{}: {} near setup X{x:.2}, Y{y:.2}, Z{z:.2} mm.",
                source.op.0,
                source.message.trim_end_matches('.')
            );
        }
        if let Self::Strategy {
            operation,
            stage,
            message,
            location: Some(location),
        } = self
            && let Ok(transform) = setup_transform(setup)
        {
            let [x, y, z] = transform(*location);
            return format!(
                "{operation} ({stage}): {} near setup X{x:.2}, Y{y:.2}, Z{z:.2} mm.",
                message.trim_end_matches('.')
            );
        }
        let text = self.to_string();
        if let Self::Pipeline { source, .. } = self
            && let Some(location) = source.location
            && let Ok(transform) = setup_transform(setup)
        {
            let [x, y, z] = transform(location.to_array());
            return text.replacen(
                &format!(
                    "({:?}) at {} mm",
                    source.stage,
                    chipwise_camcore::pipeline::point_text(location.to_array())
                ),
                &format!(
                    "({:?}) near setup X{x:.2}, Y{y:.2}, Z{z:.2} mm",
                    source.stage
                ),
                1,
            );
        }
        text
    }
}

fn component_name(component: ComponentKind) -> &'static str {
    match component {
        ComponentKind::Cutter => "cutter body",
        ComponentKind::Neck => "tool neck",
        ComponentKind::Shank => "tool shank",
        ComponentKind::Holder => "tool holder",
        ComponentKind::SpindleNose => "spindle nose",
    }
}

/// Machine findings name profile bodies, tool components and scene obstacles.
fn machine_name(name: &str) -> String {
    match name {
        "target" => "part".into(),
        "in-process stock" => "stock".into(),
        "spindle_nose" => "spindle nose".into(),
        other => other.to_owned(),
    }
}

/// The unit of the boundary budget a stock model ran out of, from the code
/// [chipwise_stockview::StockError::finding] gives it.
fn stock_boundary_unit(refusal: &chipwise_finding::Finding) -> Option<&str> {
    (refusal.code.scope() == chipwise_finding::code::STOCK)
        .then(|| refusal.code.name().strip_prefix("boundary_"))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roughing_stock_left_codes_survive_rewording() {
        use chipwise_camcore::pipeline::{PlanError, Stage};
        use chipwise_finding::Class;
        use chipwise_toolpath::OpId;

        for (kind, code) in [
            (
                PlanErrorKind::RoughingKeepOutsCoverStock,
                "roughing_keep_outs_cover_stock",
            ),
            (
                PlanErrorKind::PickedRoughingFloorUnreachable,
                "picked_roughing_floor_unreachable",
            ),
        ] {
            let failure = |message| {
                NextPlanError::from(PlanError::new(
                    &OpId("rough".into()),
                    Stage::Pattern,
                    None,
                    kind.clone(),
                    message,
                ))
            };
            let first = failure("First explanation.");
            let revised = failure("New wording.");
            assert!(first.leaves_stock() && revised.leaves_stock());
            let finding = first.finding();
            assert_eq!(finding.id(), revised.finding().id());
            assert_eq!(finding.code.as_str(), format!("plan.{code}"));
            assert_eq!(finding.class, Class::Skipped);
            assert_eq!(revised.diagnostic(&Value::Null)["code"], code);
            assert_eq!(revised.diagnostic(&Value::Null)["detail"], "New wording.");
        }
    }

    /// A stock model's refusal is read by its code: a blank too large at
    /// this tolerance, or a boundary over its budget, is `stock_too_large`
    /// whatever it says; another budget or a model's own words are not.
    #[test]
    fn stock_refusals_are_classified_by_code_not_words() {
        use chipwise_finding::{Class, Finding, Severity, code};
        use chipwise_stockview::StockError;

        let refused = |refusal: Finding| NextPlanError::Stock {
            operation: "face".into(),
            refusal: Box::new(refusal),
        };
        let too_large = |detail: &str| Finding {
            observed: Some(0.36),
            limit: Some(0.28),
            detail: Some(detail.into()),
            ..Finding::new(code::STOCK_TOO_LARGE, Class::Inconclusive, Severity::Error)
        };
        let first = refused(too_large("It fits at a tolerance of 0.18 mm or coarser."));
        let reworded = refused(too_large("Use 0.18 mm."));
        for error in [&first, &reworded] {
            let diagnostic = error.diagnostic(&Value::Null);
            assert_eq!(diagnostic["code"], "stock_too_large");
            assert_eq!(diagnostic["stage"], "Stock");
            assert!(diagnostic.get("boundaryBudget").is_none());
            let finding = error.finding();
            assert_eq!(finding.code, code::STOCK_TOO_LARGE);
            assert_eq!(finding.op.as_deref(), Some("face"));
            assert_eq!((finding.observed, finding.limit), (Some(0.36), Some(0.28)));
        }
        assert_eq!(
            first.diagnostic(&Value::Null)["detail"],
            "It fits at a tolerance of 0.18 mm or coarser."
        );
        assert_eq!(first.finding().id(), reworded.finding().id());
        assert_eq!(
            first.to_string(),
            "face: Could not model stock for this operation. It fits at a tolerance of 0.18 mm or coarser. Later operations use the last good stock."
        );

        let boundary = refused(
            StockError::BoundaryBudget(chipwise_geom::BoundaryBudget::Triangles { limit: 7 })
                .finding(),
        );
        assert_eq!(boundary.finding().code.as_str(), "stock.boundary_triangles");
        let diagnostic = boundary.diagnostic(&Value::Null);
        assert_eq!(diagnostic["code"], "stock_too_large");
        assert_eq!(
            diagnostic["boundaryBudget"],
            json!({"unit":"triangles","limit":7})
        );

        // A motion budget is not the stock's size, and a model's words are
        // never read for one.
        for error in [
            StockError::LimitExceeded("Stock motion budget exceeded"),
            StockError::Simulation(
                "Stock needs at least 9 bytes, exceeding the 8 byte dexel archive budget".into(),
            ),
        ] {
            let refusal = refused(error.finding());
            assert_eq!(refusal.diagnostic(&Value::Null)["code"], "unspecified");
            assert_eq!(refusal.finding().class, Class::Inconclusive);
        }
    }

    /// Why a region has no motion is the kind the producer gave it, not its
    /// sentence: the sentences that once picked a code are now just words.
    #[test]
    fn empty_motion_is_classified_by_kind_not_words() {
        use chipwise_camcore::pipeline::{PlanError, Stage};
        use chipwise_finding::Class;
        use chipwise_toolpath::OpId;

        let wall =
            "No part of the selected wall is reachable with this cutter. Select a smaller cutter.";
        let resolved = "No continuous cutting motion remains in the selected region.";
        for (kind, code, class) in [
            (
                PlanErrorKind::CutterTooLarge,
                "cutter_too_large",
                Class::Unreachable,
            ),
            (
                PlanErrorKind::MotionRemoved,
                "motion_removed",
                Class::Skipped,
            ),
            (PlanErrorKind::RegionEmpty, "empty_region", Class::Skipped),
        ] {
            let failures = [wall, resolved, "Other words."].map(|message| {
                NextPlanError::from(PlanError::new(
                    &OpId("finish".into()),
                    Stage::Pattern,
                    None,
                    kind.clone(),
                    message,
                ))
            });
            for failure in &failures {
                assert_eq!(failure.diagnostic(&Value::Null)["code"], code, "{failure}");
                let finding = failure.finding();
                assert_eq!(finding.code.as_str(), format!("plan.{code}"));
                assert_eq!(finding.class, class);
                assert_eq!(finding.id(), failures[0].finding().id());
            }
        }
    }

    #[test]
    fn misleading_roughing_message_does_not_make_other_errors_stock_left() {
        use chipwise_camcore::pipeline::{PlanError, Stage};
        use chipwise_toolpath::OpId;

        let message = "Unexpected adapter failure: keep-outs cover all the stock. The selected tool cannot reach the picked roughing floor";
        let op = OpId("rough".into());
        for kind in [PlanErrorKind::InvalidInput, PlanErrorKind::RegionEmpty] {
            let error =
                NextPlanError::from(PlanError::new(&op, Stage::Pattern, None, kind, message));
            assert!(!error.leaves_stock());
        }
        let strategy = NextPlanError::Strategy {
            operation: op.0,
            stage: "Pattern".into(),
            location: None,
            message: message.into(),
        };
        assert!(!strategy.leaves_stock());
    }

    #[test]
    fn machine_findings_name_both_bodies_and_travel_names_the_axis() {
        use chipwise_camcore::pipeline::{PlanError, PoseHit, Stage};
        use chipwise_geom::Point3;
        use chipwise_toolpath::OpId;

        let setup = json!({"origin_model":[0.,0.,0.],"rotation":[[1,0,0],[0,1,0],[0,0,1]]});
        let failure = |kind, first: &str, second: &str, unresolved| NextPlanError::Pipeline {
            linear_lead_proven: false,
            source: Box::new(PlanError::machine(
                &OpId("op".into()),
                Stage::Clearance,
                PoseHit {
                    kind,
                    first: first.into(),
                    second: second.into(),
                    location: Point3::new(1., 2., 3.),
                    unresolved,
                },
            )),
            stage: "Plan".into(),
            message: String::new(),
        };
        let hit = failure(PoseHitKind::Body, "A bearing stand", "target", false).diagnostic(&setup);
        assert_eq!(hit["code"], "machine_collision");
        assert_eq!(
            hit["detail"],
            "The A bearing stand would hit the part at this point."
        );
        assert_eq!(hit["bodies"], json!(["A bearing stand", "part"]));
        assert_eq!(hit["at"], json!({"frame":"setup","xyz":[1.,2.,3.]}));
        let uncertain = failure(PoseHitKind::Body, "A bearing stand", "target", true);
        assert_eq!(uncertain.finding().code.as_str(), "plan.machine_clearance");
        assert_eq!(uncertain.diagnostic(&setup)["code"], "machine_clearance");
        let travel = failure(PoseHitKind::Travel, "X axis", "", false).diagnostic(&setup);
        assert_eq!(travel["code"], "machine_travel");
        assert_eq!(
            travel["detail"],
            "The X axis would leave its travel at this point."
        );
    }

    /// A blocked entry and a wear lead are told apart by what the linker
    /// reported, and both keep where it happened in setup coordinates.
    #[test]
    fn entry_and_wear_lead_refusals_are_classified_with_their_setup_location() {
        use chipwise_camcore::pipeline::{PlanError, Stage};
        use chipwise_geom::Point3;
        use chipwise_toolpath::OpId;

        // The setup origin is at model [10, 20, 30], turned a quarter about X.
        let setup = json!({"origin_model":[10.,20.,30.],"rotation":[[1,0,0],[0,0,1],[0,-1,0]]});
        let failure = |kind, message: &str, proven| NextPlanError::Pipeline {
            linear_lead_proven: proven,
            source: Box::new(PlanError::new(
                &OpId("op".into()),
                Stage::Linking,
                Some(Point3::new(11., 24., 32.)),
                kind,
                message,
            )),
            stage: "Plan".into(),
            message: String::new(),
        };
        let at = json!({"frame":"setup","xyz":[1.,2.,-4.]});
        let mut entry = failure(
            PlanErrorKind::NoAdmissibleEntry,
            "Changed explanation",
            false,
        );
        let NextPlanError::Pipeline { source, .. } = &mut entry else {
            unreachable!()
        };
        source.link_refusal = Some(LinkRefusal::Entry {
            block: Some(EntryBlock::Holder),
            stock_above_tip_mm: Some(4.021),
        });
        assert_eq!(entry.finding().observed, Some(4.021));
        let entry = entry.diagnostic(&setup);
        assert_eq!(entry["code"], "entry_blocked");
        assert_eq!(entry["stage"], "Linking");
        assert_eq!(entry["entryBlock"], "holder");
        assert_eq!(entry["stockAboveTipMm"], 4.021);
        assert_eq!(entry["at"], at);
        for wording in [
            "The tool assembly cannot clear target.",
            "The shank or holder cannot clear stock on this cutting piece.",
        ] {
            let generic = failure(PlanErrorKind::CollisionUnresolved, wording, false);
            assert_eq!(generic.diagnostic(&setup)["code"], "unspecified");
        }
        let mut stock = failure(
            PlanErrorKind::CollisionUnresolved,
            "Changed explanation",
            false,
        );
        let NextPlanError::Pipeline { source, .. } = &mut stock else {
            unreachable!()
        };
        source.link_refusal = Some(LinkRefusal::CutStockClearance);
        let stock = stock.diagnostic(&setup);
        assert_eq!(stock["code"], "stock_clearance");
        assert_eq!(stock["at"], at);

        for (kind, code) in [
            (ObstacleKind::Part, "tool_clearance"),
            (ObstacleKind::Fixture, "fixture_clearance"),
        ] {
            let mut error = failure(
                PlanErrorKind::CollisionUnresolved,
                "Changed explanation",
                false,
            );
            let NextPlanError::Pipeline { source, .. } = &mut error else {
                unreachable!()
            };
            let witness = Point3::new(12., 23., 31.);
            source.assembly_contact = Some(Box::new(chipwise_contact::Contact {
                obstacle_name: "renamed".into(),
                obstacle_kind: kind,
                tool_component: ComponentKind::Holder,
                surface_class: chipwise_cutter::SegmentRole::NonCutting,
                witness_part_point: witness,
                witness_tool_point: witness,
                face_id: None,
                distance: 0.125,
                margin: -0.25,
                buried: false,
            }));
            let diagnostic = error.diagnostic(&setup);
            assert_eq!(diagnostic["code"], code);
            assert_eq!(error.finding().observed, Some(0.125));
            assert_eq!(error.finding().limit, Some(0.375));
            assert_eq!(diagnostic["signedDistanceMm"], 0.125);
            assert_eq!(diagnostic["requiredClearanceMm"], 0.375);
            let mut named = setup.clone();
            named["fixtures"] = json!([{"id":"renamed","label":"Upper jaw"}]);
            let named = error.diagnostic(&named);
            if kind == ObstacleKind::Fixture {
                assert_eq!(named["fixture"], "renamed");
                assert_eq!(named["fixtureLabel"], "Upper jaw");
                assert!(named["detail"].as_str().unwrap().contains("Upper jaw"));
            } else {
                assert!(named.get("fixtureLabel").is_none());
            }
            assert_eq!(diagnostic["penetrationMm"], 0.0);
            assert_eq!(diagnostic["contactAt"]["xyz"], json!([2., 1., -3.]));
            assert_eq!(diagnostic["at"], at);
        }

        let bare = failure(PlanErrorKind::NoAdmissibleEntry, "No entry.", false).diagnostic(&setup);
        assert_eq!(bare["code"], "entry_blocked");
        assert_eq!(bare["detail"], "");

        let fake = failure(
            PlanErrorKind::NoAdmissibleEntry,
            "Wear compensation needs a checked linear lead-in. Incoming stock stands 3 mm.",
            true,
        )
        .diagnostic(&setup);
        assert_eq!(fake["code"], "entry_blocked");
        assert!(fake["stockAboveTipMm"].is_null() && fake["linearLeadProven"].is_null());
        for (kind, reason, side, code) in [
            (
                PlanErrorKind::NoAdmissibleEntry,
                LinkRefusal::WearLeadIn,
                "in",
                "plan.wear_lead_in",
            ),
            (
                PlanErrorKind::CollisionUnresolved,
                LinkRefusal::WearLeadOut,
                "out",
                "plan.wear_lead_out",
            ),
        ] {
            let mut error = failure(kind, "New explanation", true);
            let NextPlanError::Pipeline { source, .. } = &mut error else {
                unreachable!()
            };
            source.link_refusal = Some(reason);
            assert_eq!(error.finding().code.as_str(), code);
            let wear = error.diagnostic(&setup);
            assert_eq!(wear["code"], "wear_lead");
            assert_eq!(wear["leadSide"], side);
            assert_eq!(wear["at"], at);
            assert_eq!(wear["linearLeadProven"] == true, side == "in");
        }
    }

    #[test]
    fn breakthrough_names_the_same_fixture_as_an_approach() {
        let setup = json!({"fixtures":[{"id":"fixture-6","label":"Clamp foot"}]});
        let error = NextPlanError::BreakthroughFixture {
            operation: "drill".into(),
            fixture: "fixture-6".into(),
            location: [0., 1., -8.],
            depth_limit_z_mm: Some(-7.),
            raise_mm: None,
        };
        let problem = error.diagnostic(&setup);
        assert_eq!(problem["fixture"], "fixture-6");
        assert_eq!(problem["fixtureLabel"], "Clamp foot");
        assert!(problem["detail"].as_str().unwrap().contains("Clamp foot"));
        assert!(error.reason(&setup).contains("Clamp foot"));
    }

    #[test]
    fn location_uses_the_physical_setup_origin_and_rotation() {
        let setup = json!({"origin_model":[10.,20.,30.],"rotation":[[1,0,0],[0,0,1],[0,-1,0]]});
        let failure = NextPlanError::Strategy {
            operation: "contour".into(),
            stage: "Contour setup".into(),
            location: Some([11., 24., 32.]),
            message: "Cannot plan here".into(),
        };
        assert!(
            failure
                .reason(&setup)
                .ends_with("near setup X1.00, Y2.00, Z-4.00 mm.")
        );
        assert_eq!(
            failure.diagnostic(&setup)["at"],
            json!({"frame":"setup","xyz":[1.,2.,-4.]})
        );
    }

    #[test]
    fn approach_path_and_contact_stay_distinct_in_a_rotated_setup() {
        use chipwise_camcore::pipeline::{EntryAttempt, PlanError, Stage};
        use chipwise_contact::ToolPose;
        use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
        use chipwise_geom::{Point3, Unit3};
        use chipwise_toolpath::OpId;

        let setup = json!({"origin_model":[10.,20.,30.],"rotation":[[1,0,0],[0,0,1],[0,-1,0]]});
        let target = Point3::new(11., 24., 32.);
        let mut error = PlanError::new(
            &OpId("op".into()),
            Stage::Linking,
            Some(target),
            PlanErrorKind::NoAdmissibleEntry,
            "No entry.",
        );
        let assembly = Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 4.0 }, 8.0).unwrap(),
            AssemblyGeometry {
                stickout: 10.0,
                shank_diameter: 4.0,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap();
        let revolved = json!(chipwise_dexel::tool::RevolvedTool::from(&assembly));
        error.entry_attempt = Some(Box::new(EntryAttempt {
            pose: ToolPose {
                tip: Point3::new(11., 28., 32.),
                axis: Unit3::Y,
            },
            descent: Some([Point3::new(11., 31., 32.), target]),
            obstacle: Some(LeadObstacle::Part),
            gouge_at: Some(Point3::new(13., 28., 32.)),
            assembly,
        }));
        let diagnostic = |error| {
            NextPlanError::Pipeline {
                linear_lead_proven: false,
                source: Box::new(error),
                stage: "Link".into(),
                message: String::new(),
            }
            .diagnostic(&setup)
        };
        let report = diagnostic(error.clone());
        assert_eq!(report["at"]["xyz"], json!([1., 2., -4.]));
        assert_eq!(report["contactAt"]["xyz"], json!([3., 2., -8.]));
        assert_eq!(
            report["entryAttempt"],
            json!({
                "frame":"setup", "axis":[0., 0., -1.], "tip":[1., 2., -8.],
                "points":[[1., 2., -11.], [1., 2., -4.]],
                "obstacle":"part", "revolved":revolved,
            })
        );
        let attempt = error.entry_attempt.as_mut().unwrap();
        attempt.descent = None;
        attempt.gouge_at = None;
        attempt.obstacle = Some(LeadObstacle::Unknown);
        let report = diagnostic(error);
        assert!(report.get("contactAt").is_none());
        assert!(report["entryAttempt"].get("points").is_none());
        assert!(report["entryAttempt"].get("obstacle").is_none());
    }

    #[test]
    fn linker_refusal_reason_says_where_in_setup_coordinates() {
        use chipwise_camcore::pipeline::{PlanError, Stage};
        use chipwise_geom::Point3;
        use chipwise_toolpath::OpId;

        let setup = json!({"origin_model":[10.,20.,30.],"rotation":[[1,0,0],[0,0,1],[0,-1,0]]});
        let source = PlanError::new(
            &OpId("op".into()),
            Stage::Linking,
            Some(Point3::new(11., 24., 32.)),
            PlanErrorKind::NoAdmissibleEntry,
            "No entry.",
        );
        let failure = NextPlanError::Pipeline {
            linear_lead_proven: false,
            message: source.to_string(),
            source: Box::new(source),
            stage: "Link".into(),
        };
        assert_eq!(
            failure.reason(&setup),
            "op (Link): op (Linking) near setup X1.00, Y2.00, Z-4.00 mm \u{2014} No entry."
        );
    }
}
