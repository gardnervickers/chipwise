use chipwise_cam::spec::{spec_for_client, spec_for_display, targets};
use serde_json::{Value, json};

use super::DiagnosticLabels;

pub(crate) const ENTRY_ADVICE: &str = "The planner could not verify a clear approach or withdrawal. Check the entry location and tool reach.";

// A planner reason starts with the operation's name ("Rough stock: ...");
// the refusal sits under that name already.
fn unnamed(reason: &str) -> &str {
    reason
        .split_once(": ")
        .map_or(reason, |(_, rest)| rest)
        .trim()
}

fn fixture_name(diagnostic: &Value) -> String {
    if let Some(label) = diagnostic["fixtureLabel"].as_str() {
        return format!("fixture “{label}”");
    }
    match diagnostic["fixture"].as_str() {
        Some(id) if id.starts_with("fixture-") => id.to_string(),
        Some(name) => format!("fixture {name}"),
        None => "fixture".to_owned(),
    }
}

fn checked_contact(diagnostic: &Value, obstacle: &str, location: &str) -> Option<String> {
    diagnostic["contactAt"].as_object()?;
    let component = diagnostic["component"].as_str()?.replace('_', " ");
    let action = if diagnostic["signedDistanceMm"].as_f64()? <= 0. {
        "contacts"
    } else {
        "falls short of the required clearance from"
    };
    Some(format!(
        "The {component} {action} the {obstacle} {location}."
    ))
}

/// The pattern can reject an authored entry before any linking attempt.
/// Preserve its operator-facing detail in both the pane and the issue list.
pub(crate) fn pattern_entry_advice(diagnostic: &Value) -> bool {
    diagnostic["stage"] == "Pattern" && diagnostic["detail"].as_str().is_some_and(|s| !s.is_empty())
}

/// Explain a known entry blocker and any measured stock height.
pub(crate) fn entry_detail(
    block: Option<&str>,
    stock_above_tip_mm: Option<f64>,
    required_clearance_mm: Option<f64>,
) -> String {
    let mut detail = match block {
        Some("boundary") => "An approach may meet remaining stock outside the selected boundary. Clear an entry opening first or choose an approach inside the boundary.".into(),
        Some("holder") => "Check shank or holder clearance at the start of this pass. Longer flutes move the shank back. Extra stickout moves the holder back.".into(),
        Some("withdrawal") => {
            let margin = required_clearance_mm.filter(|mm| *mm > 0.)
                .map_or_else(String::new, |mm| format!("{mm:.2} mm of "));
            format!("Could not verify {margin}clearance from stock above the flutes when retracting from the previous pass. Check the tool profile and remaining wall stock.")
        }
        _ => String::new(),
    };
    if let Some(height) = stock_above_tip_mm.filter(|height| *height > 0.) {
        if !detail.is_empty() {
            detail.push(' ');
        }
        detail.push_str(&format!(
            "Incoming stock stands {height:.2} mm above the tool tip at this entry point."
        ));
    }
    detail
}

pub(super) fn refusal(outcome: &Value, kind: &str, labels: &DiagnosticLabels) -> Value {
    let diagnostic = &outcome["diagnostic"];
    let code = if outcome["status"] == "unavailable" {
        "no_strategy"
    } else {
        diagnostic["code"].as_str().unwrap_or("unspecified")
    };
    let stage = diagnostic["stage"]
        .as_str()
        .unwrap_or(if code == "no_strategy" {
            "Strategy"
        } else {
            "Planning"
        });
    let mut detail = labels.text(diagnostic["detail"].as_str().unwrap_or(""));
    let field = |label: &str, field: &str| json!({"label":label, "field":field});
    let mut actions = Vec::new();
    let title = match code {
        "axis_policy_conflict" => "Tool axis policy conflicts with the planned motion",
        "unsupported_chart" => "Strategy cannot use this machining surface",
        "no_tool" => "No matching tool in the catalog",
        "invalid_selection" => {
            let keys = diagnostic["settings"]
                .as_object()
                .into_iter()
                .flat_map(|settings| settings.keys())
                .map(|key| super::client_param(key))
                .collect::<Vec<_>>();
            let label = match keys.as_slice() {
                ["boundary", "containment"] => "Clear both boundaries".into(),
                [key] => format!(
                    "Clear saved {}",
                    match *key {
                        "avoid" => "avoid zones",
                        "slopeMin" => "minimum slope",
                        "slopeMax" => "maximum slope",
                        "containment" => "rectangle",
                        field => field,
                    }
                ),
                _ => "Clear invalid settings".into(),
            };
            actions.push(json!({"label":label,"patch":{"reset":keys}}));
            "Invalid saved selection"
        }
        "entry_blocked" if pattern_entry_advice(diagnostic) => {
            if kind == chipwise_cam::spec::adaptive::KIND {
                use chipwise_cam::spec::settings::{OUTSIDE_ONLY, PREPARED_START};
                actions.push(field("Review prepared start…", PREPARED_START.client));
                actions.push(field("Review outside entry…", OUTSIDE_ONLY.client));
            }
            "No clear approach to the cut"
        }
        "entry_blocked" => {
            let stock = diagnostic["stockAboveTipMm"]
                .as_f64()
                .filter(|height| *height > 0.);
            let block = diagnostic["entryBlock"].as_str();
            detail = entry_detail(block, stock, diagnostic["requiredClearanceMm"].as_f64());
            let obstruction = match diagnostic["entryAttempt"]["obstacle"].as_str() {
                Some("part") => Some("retained part".to_owned()),
                Some("stock") => Some("remaining stock".to_owned()),
                Some("fixture") => Some(fixture_name(diagnostic)),
                Some("keepout") => Some("keep-out zone".to_owned()),
                _ => None,
            };
            if block.is_none()
                && let Some(obstruction) = &obstruction
            {
                let where_checked = if diagnostic["entryAttempt"]["points"].is_array() {
                    "along the marked approach"
                } else {
                    "at the marked tool position"
                };
                let finding = checked_contact(diagnostic, obstruction, where_checked)
                    .unwrap_or_else(|| {
                        format!(
                            "Could not verify clearance from the {obstruction} {where_checked}."
                        )
                    });
                detail = format!("{finding} {detail}").trim_end().to_owned();
            }
            if block == Some("boundary")
                && spec_for_client(kind)
                    .or_else(|| spec_for_display(kind))
                    .is_some_and(|spec| {
                        spec.settings
                            .iter()
                            .any(|field| field.client == "allowFinishRamps")
                    })
            {
                actions.push(field("Review cutting ramps…", "allowFinishRamps"));
            } else if matches!(kind, "parallel" | "waterline" | "contour") {
                actions.push(field("Change depth limit…", "floorZ"));
            } else {
                if kind == chipwise_cam::spec::adaptive::KIND {
                    actions.push(field("Reduce stepdown…", "stepdown"));
                }
                actions.push(field("Review cutter…", "toolId"));
            }
            if block.is_none() && obstruction.is_none() {
                let advice = if kind == chipwise_cam::spec::adaptive::KIND {
                    "Reduce stepdown to try a shallower entry into the remaining stock."
                } else {
                    ENTRY_ADVICE
                };
                detail = format!("{detail} {advice}").trim_start().to_owned();
            }
            match block {
                Some("boundary") => "Entry blocked at the machining boundary",
                Some("holder") => "Entry clearance is unverified",
                Some("withdrawal") => "Retract clearance unverified",
                _ if obstruction.is_some() && diagnostic["contactAt"].is_object() => {
                    "Approach fails clearance"
                }
                _ if obstruction.is_some() => "Entry clearance is unverified",
                _ => "No clear approach to the cut",
            }
        }
        "thread_pilot_missing" => {
            if let Ok([x, y, z]) =
                serde_json::from_value::<[f64; 3]>(diagnostic["at"]["xyz"].clone())
            {
                detail = format!(
                    "{} at setup X{x:.2}, Y{y:.2}, Z{z:.2} mm.",
                    detail.trim_end_matches('.')
                );
            }
            "Pilot hole required before threading"
        }
        "breakthrough_fixture" => {
            if let Some(raise) = diagnostic["raiseMm"].as_f64() {
                let raise = (raise * 100.0).ceil() / 100.0;
                actions.push(field(
                    &format!("Raise on parallels by {raise:.2} mm…"),
                    "underStockClearance",
                ));
            } else {
                actions.push(field("Move the fixture clear of the drill…", "fixtures"));
            }
            if let Some(limit) = diagnostic["depthLimitZ"].as_f64() {
                actions.push(json!({
                    "label":format!("Limit drill tip to Z {limit:.2} mm"),
                    "patch":{"params":{"depthZ":limit}},
                }));
                detail.push_str(" Limiting depth can leave the hole incomplete.");
            }
            "Fixture blocks drill breakthrough"
        }
        "hole_part_collision" => "The part blocks this hole",
        "finish_stock" if diagnostic["finishStockLimit"] == "equivalentWidth" => {
            "High flank contact during finishing"
        }
        "finish_stock" => "Too much stock for finishing",
        "finish_stock_unresolved" => "Could not verify stock for finishing",
        "stock_clearance" if diagnostic["stockOutcome"] == "contact" => {
            "Tool assembly contacts stock"
        }
        "stock_clearance" if diagnostic["stockOutcome"] == "unresolved" => {
            "Clearance from stock unresolved"
        }
        "stock_clearance" => "Could not verify shank and holder clearance from stock",
        "tab_setup" | "tab_placement" => {
            if code == "tab_setup" {
                actions.push(field("Review depth limit…", "floorZ"));
            }
            actions.push(field("Review tab placement…", "tabPlacement"));
            "Holding tabs could not be generated"
        }
        "cutter_too_large" => {
            actions.push(field("Choose a smaller cutter…", "toolId"));
            "Cutter is too large for the selection"
        }
        "motion_removed" => {
            actions.push(field("Review cutter…", "toolId"));
            "No pass clears the part, fixtures and stock"
        }
        "wear_lead" => {
            let title = match diagnostic["leadSide"].as_str() {
                Some("in") => {
                    detail = "The control needs a straight move to start wear compensation.".into();
                    if diagnostic["linearLeadProven"] == true {
                        actions.push(json!({"label":"Use line, 2 mm","patch":{"params":{"leadInRadius":0.0,"leadInLine":2.0,"leadInPerpendicular":true}}}));
                    } else {
                        actions.push(field("Change lead-in…", "leadInLine"));
                    }
                    "Wear needs a straight lead-in"
                }
                Some("out") => {
                    detail =
                        "The control needs a straight move to cancel wear compensation.".into();
                    actions.push(field("Change lead-out…", "leadOutLine"));
                    "Wear needs a straight lead-out"
                }
                _ => {
                    detail =
                        "The control needs straight moves to start and cancel wear compensation."
                            .into();
                    "Wear needs a straight lead"
                }
            };
            actions.push(field("Change compensation…", "compensation"));
            title
        }
        "stock_too_large" => {
            actions.push(field("Review stock…", "stock"));
            "Stock is too large at this tolerance"
        }
        "stock_section_limit" => {
            actions.push(field("Select smaller floor regions…", "targets"));
            "Roughing section is too large at this tolerance"
        }
        "tool_assembly_conflict" => {
            actions.push(json!({"label":"Use setup stickout","patch":{"reset":["stickout"]}}));
            "Stickout conflicts with the setup assembly"
        }
        "flute_length" => {
            actions.push(field("Choose a cutter with longer flutes…", "toolId"));
            "Tool flutes are too short"
        }
        "tool_clearance" => {
            actions.push(field("Choose a cutter with more reach…", "toolId"));
            if spec_for_client(kind)
                .or_else(|| spec_for_display(kind))
                .is_some_and(|strategy| strategy.native_kind == targets::ROUGHING)
            {
                detail.push_str(
                    " Choose a longer-reach assembly and recalculate the cutting data, or limit this cut to shallower pockets. Select a shallower pocket floor in the viewport to add a targeted roughing cut.",
                );
                actions.push(field("Select shallower pockets…", "targets"));
            }
            "Tool assembly clearance blocked"
        }
        "fixture_clearance" => {
            if let Some(contact) =
                checked_contact(diagnostic, &fixture_name(diagnostic), "at this point")
            {
                detail = contact;
            }
            actions.push(field("Move the fixture clear…", "fixtures"));
            actions.push(field("Choose a cutter with more reach…", "toolId"));
            if diagnostic["signedDistanceMm"]
                .as_f64()
                .is_some_and(|mm| mm > 0.)
            {
                "Insufficient clearance from a fixture"
            } else {
                "Tool assembly would hit a fixture"
            }
        }
        "machine_collision" | "machine_clearance" => {
            actions.push(field("Change tool axis…", "orientation"));
            actions.push(field("Review workholding…", "fixtures"));
            if code == "machine_clearance" {
                "Could not verify machine clearance"
            } else {
                "Machine would collide"
            }
        }
        "machine_travel" => {
            actions.push(field("Change tool axis…", "orientation"));
            actions.push(field("Review stock and origin…", "stock"));
            "Outside machine travel"
        }
        "empty_region" => {
            if kind == "facing" {
                actions.push(field("Change depth limit…", "floorZ"));
            } else {
                actions.push(field("Review selection…", "targets"));
            }
            "No cutting passes in this region"
        }
        "unreachable" => {
            actions.push(field("Change tool axis…", "orientation"));
            "Tool axis is outside machine travel"
        }
        "no_strategy" => {
            if let Some(name) = super::rows(&super::libraries()["operationKinds"])
                .find(|item| item["id"] == kind)
                .and_then(|item| item["name"].as_str())
            {
                detail = format!("{name} has no toolpath strategy yet.");
            }
            "No strategy available yet"
        }
        _ => {
            if matches!(kind, "parallel" | "waterline" | "contour" | "facing") {
                actions.push(field("Review selection…", "targets"));
            }
            "No toolpath generated"
        }
    };
    // Without a known code, a short plain reason is the title ("not
    // available in this build" says more than "No toolpath"). A long
    // planner message gets a plain title and stays only behind Details.
    let reason = labels.text(unnamed(outcome["reason"].as_str().unwrap_or("")));
    let mut technical = String::new();
    let title = if code == "unspecified" && !reason.is_empty() {
        detail.clear();
        match plain_title(&reason) {
            _ if reason.ends_with("this setup has nothing it can find by itself.") => {
                "Select geometry for this toolpath".into()
            }
            Some(plain) => {
                technical = crate::api::round_numbers(&reason);
                plain.to_owned()
            }
            None => reason,
        }
    } else {
        title.to_owned()
    };
    if let Some(name) = diagnostic["firstOmittedSweep"]
        .as_str()
        .and_then(|id| labels.operation(id))
    {
        detail = format!(
            "Fix the stock collision on {name} first. Simulation shows that cut, but planning leaves its material in place. {detail}"
        ).trim_end().to_owned();
    }
    let mut result =
        json!({"code":code,"stage":stage,"title":title,"detail":detail,"actions":actions});
    if let Some(budget) = diagnostic.get("boundaryBudget") {
        result["boundaryBudget"] = budget.clone();
    }
    if matches!(code, "finish_stock" | "finish_stock_unresolved") {
        for key in [
            "finishStockLimit",
            "finishStockLimitMm",
            "finishStockCheckedLimitMm",
            "flankContactDegrees",
            "flankContactLimitDegrees",
            "flankSampleHeightMm",
        ] {
            if let Some(value) = diagnostic.get(key) {
                result[key] = value.clone();
            }
        }
        if code == "finish_stock" {
            let measure = if diagnostic["finishStockLimit"] == "equivalentWidth" {
                "equivalentSideWidthMm"
            } else {
                "finishStockObservedMm"
            };
            if let Some(value) = diagnostic.get(measure) {
                result[measure] = value.clone();
            }
        }
    }
    if !technical.is_empty() {
        result["technical"] = json!(technical);
    }
    for key in [
        "at",
        "contactAt",
        "entryAttempt",
        "component",
        "penetrationMm",
        "signedDistanceMm",
        "requiredClearanceMm",
        "fixture",
        "fixtureLabel",
        "bodies",
        "entryBlock",
        "stockAboveTipMm",
        "stockOutcome",
        "stockReason",
        "stockComponent",
        "stockSpan",
        "stockItem",
        "leadSide",
    ] {
        if let Some(value) = diagnostic.get(key) {
            result[key] = value.clone();
        }
    }
    result
}

/// A plain title for a planner message too technical to show as it is, or
/// `None` when the message is short and plain enough to be the title.
fn plain_title(reason: &str) -> Option<&'static str> {
    if let Some(message) = super::motion_message(reason) {
        return Some(message);
    }
    // "Mill bed cannot clear Vise base below stock": two machine or fixture
    // bodies, named. A body's name can hold the word "stock"; that is not
    // the cutter meeting stock (ux40 r2 S2).
    // The planner's own sentences ("The tool assembly cannot clear ...", "A
    // hole cycle rapid cannot clear ...") start with an article; a body hit
    // starts with the body's name.
    if let Some((before, _)) = reason.split_once(" cannot clear ") {
        let subject = before
            .rsplit([':', '\u{2014}'])
            .next()
            .unwrap_or(before)
            .trim();
        if !subject.is_empty() && !subject.starts_with("The ") && !subject.starts_with("A ") {
            return Some("Machine would collide");
        }
    }
    let rapid = reason.contains("(Rapid)") || reason.contains("rapid");
    // Stock met by the tool, not any sentence naming stock: "The setup's
    // keep-outs cover all the stock this toolpath would rough" is no move
    // into stock (ux40 r2 S10).
    let lower = reason.to_lowercase();
    let stock = [
        "into stock",
        "stock contact",
        "stock cutter contact",
        "contacts stock",
        "touch stock",
        "incoming stock",
    ]
    .iter()
    .any(|words| lower.contains(words));
    if rapid && stock {
        return Some("A rapid move would touch stock");
    }
    if rapid {
        return Some("A rapid move would hit the part");
    }
    let technical = reason.len() > 90
        || reason.contains('[')
        || reason.chars().filter(char::is_ascii_digit).count() > 8;
    technical.then_some(if stock {
        "A move would run into stock"
    } else {
        "This toolpath couldn't be made"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_motion_errors_and_missing_picks_have_distinct_operator_titles() {
        let labels = DiagnosticLabels::new(None, None);
        for (reason, title) in [
            (
                "Mill slot: Pick what it should cut: this setup has nothing it can find by itself.",
                "Select geometry for this toolpath",
            ),
            (
                "Mill slot: Move duration is outside the representable range",
                "Could not calculate a valid time for a move",
            ),
            (
                "Mill slot (AxisPolicy): A cutting guide needs a valid tangent from distinct points.",
                "The cut has no usable approach direction",
            ),
        ] {
            let info = refusal(
                &json!({"status":"refused","reason":reason}),
                "slot",
                &labels,
            );
            assert_eq!(info["title"], title, "{info}");
            assert_eq!(info["detail"], "", "{info}");
        }
    }

    #[test]
    fn a_short_cutter_shows_the_reach_on_the_operation() {
        let detail = "This hole needs 22.50 mm of axial cutting reach. The tool has 22.00 mm. Choose an end mill with longer flutes that fits the bore.";
        let info = refusal(
            &json!({"status":"refused","diagnostic":{"code":"flute_length","detail":detail}}),
            "bore",
            &DiagnosticLabels::new(None, None),
        );
        assert_eq!(info["title"], "Tool flutes are too short");
        assert_eq!(info["detail"], detail);
    }

    #[test]
    fn a_stock_refusal_names_the_first_colliding_cut_omitted_from_planning() {
        let mut draft = crate::draft::Draft::new("bracket.step", "");
        draft.engine.operations.push(chipwise_cam::Operation {
            id: "rough1".into(),
            name: "Rough stock".into(),
            ..chipwise_cam::Operation::new(chipwise_cam::spec::OpKind::Roughing)
        });
        let labels = DiagnosticLabels::new(Some(&draft), None);
        let info = refusal(
            &json!({"status":"refused","diagnostic":{
                "code":"flute_length","detail":"This hole needs 44 mm of reach.",
                "firstOmittedSweep":"rough1"
            }}),
            "drill",
            &labels,
        );
        let detail = info["detail"].as_str().unwrap();
        assert!(detail.contains("Rough stock"), "{detail}");
        assert!(detail.contains("44 mm"), "{detail}");
    }

    #[test]
    fn a_long_planner_message_gets_a_plain_title_and_keeps_its_words_as_details() {
        let reason = "Adaptive Roughing (Link): Adaptive Roughing (Linking) at [24.86245353159852, 1.2020202020202007, 35.1770767654423] mm — Prepared level 0 pass 26, source chord 2653, move 2649 (Rapid): dexel stock cutter contact (depth is a certified lower bound), contact depth 0.001381717 mm";
        let info = refusal(
            &json!({"status":"refused","reason":reason}),
            "x",
            &DiagnosticLabels::new(None, None),
        );
        assert_eq!(info["title"], "A rapid move would touch stock");
        assert_eq!(info["detail"], "");
        let technical = info["technical"].as_str().unwrap();
        assert!(technical.starts_with("Adaptive Roughing (Linking) at [24.86, 1.2, 35.18] mm"));
        // A short plain reason is still the title, with nothing behind it.
        let info = refusal(
            &json!({"status":"refused","reason":"Rough: not available in this build"}),
            "x",
            &DiagnosticLabels::new(None, None),
        );
        assert_eq!(info["title"], "not available in this build");
        assert!(info.get("technical").is_none());
    }

    #[test]
    fn a_boundary_refusal_keeps_its_limit_and_unit() {
        let labels = DiagnosticLabels::new(None, None);
        let budget = json!({"unit":"triangles","limit":5000});
        let outcome = json!({"status":"refused","diagnostic":{
            "code":"stock_too_large","boundaryBudget":budget,"detail":"Boundary unavailable."
        }});
        let presented = refusal(&outcome, "parallel", &labels);
        assert_eq!(presented["boundaryBudget"], budget);
        assert_eq!(presented["code"], "stock_too_large");
    }
    /// A cutter too large for its selection points at the cutter; motion
    /// removed by clearance keeps the planner's cause as its detail.
    #[test]
    fn empty_motion_codes_have_their_own_titles() {
        let labels = DiagnosticLabels::new(None, None);
        for (code, title, detail) in [
            (
                "cutter_too_large",
                "Cutter is too large for the selection",
                "Every contour offset collapsed.",
            ),
            (
                "motion_removed",
                "No pass clears the part, fixtures and stock",
                "No continuous cutting motion can be certified clear of setup fixtures: vise.",
            ),
        ] {
            let outcome = json!({"status":"refused","reason":"Finish: words",
                "diagnostic":{"code":code,"detail":detail}});
            let info = refusal(&outcome, "contour", &labels);
            assert_eq!(info["code"], code);
            assert_eq!(info["title"], title);
            assert_eq!(info["detail"], detail);
            assert_eq!(info["actions"][0]["field"], "toolId");
        }
    }

    #[test]
    fn equivalent_width_preserves_the_angular_witness_on_a_refused_finish() {
        let labels = DiagnosticLabels::new(None, None);
        let outcome = json!({"status":"refused","diagnostic":{
            "code":"finish_stock", "detail":"Estimated 90° of contact.",
            "finishStockLimit":"equivalentWidth","finishStockLimitMm":1.,
            "finishStockCheckedLimitMm":1.03,"equivalentSideWidthMm":3.,
            "flankContactLimitDegrees":49.,
            "flankContactDegrees":90., "flankSampleHeightMm":0.55,
        }});
        let info = refusal(&outcome, "floor_finish", &labels);
        assert_eq!(info["title"], "High flank contact during finishing");
        assert!(info.get("finishStockObservedMm").is_none());
        for key in [
            "finishStockLimit",
            "finishStockLimitMm",
            "finishStockCheckedLimitMm",
            "equivalentSideWidthMm",
            "flankContactDegrees",
            "flankContactLimitDegrees",
            "flankSampleHeightMm",
        ] {
            assert_eq!(info[key], outcome["diagnostic"][key], "{key}");
        }
    }

    #[test]
    fn unresolved_finishing_refusal_does_not_claim_an_excess() {
        let labels = DiagnosticLabels::new(None, None);
        let outcome = json!({"status":"refused","diagnostic":{
            "code":"finish_stock_unresolved","detail":"Width query did not converge.",
            "finishStockLimit":"width","finishStockLimitMm":0.2,
            "finishStockCheckedLimitMm":0.21,"finishStockObservedMm":5.0,
            "at":{"frame":"setup","xyz":[1.,2.,3.]}
        }});
        let info = refusal(&outcome, "contour", &labels);
        assert_eq!(info["title"], "Could not verify stock for finishing");
        assert_eq!(info["finishStockLimit"], "width");
        assert_eq!(info["finishStockLimitMm"], 0.2);
        assert_eq!(info["finishStockCheckedLimitMm"], 0.21);
        assert!(info.get("finishStockObservedMm").is_none());
        assert_eq!(info["at"], outcome["diagnostic"]["at"]);
    }

    /// A machine body that hits a fixture is a machine collision, even when
    /// a body's name holds the word "stock" (ux40 r2 S2).
    #[test]
    fn clearance_evidence_does_not_claim_an_unproved_collision() {
        let labels = DiagnosticLabels::new(None, None);
        let present = |diagnostic: Value| {
            refusal(
                &json!({"status":"refused","diagnostic":diagnostic}),
                "parallel",
                &labels,
            )
        };
        let info = present(json!({"code":"fixture_clearance", "fixture":"clamp",
            "signedDistanceMm":0.125,"requiredClearanceMm":0.375,"penetrationMm":0.0}));
        assert_eq!(info["title"], "Insufficient clearance from a fixture");
        assert_eq!(info["fixture"], "clamp");
        assert_eq!(info["signedDistanceMm"], 0.125);
        assert_eq!(info["requiredClearanceMm"], 0.375);
        assert_eq!(
            present(json!({"code":"machine_clearance"}))["title"],
            "Could not verify machine clearance"
        );
        assert_eq!(
            present(json!({"code":"machine_collision"}))["title"],
            "Machine would collide"
        );
    }

    #[test]
    fn a_body_hit_is_not_read_as_stock() {
        let labels = DiagnosticLabels::new(None, None);
        let reason = "Drill: Drill (Linking) at [12.000001, -4.5, 30.25] mm \u{2014} Mill bed cannot clear Vise base below stock";
        let info = refusal(&json!({"status":"refused","reason":reason}), "x", &labels);
        assert_eq!(info["title"], "Machine would collide");
        // The planner's own clearance sentences keep their titles.
        for (reason, title) in [
            (
                "Drill: The tool assembly cannot clear target. Choose a longer-reach assembly and recalculate the cutting data for this deep hole at [1.25, 2.5, 3.75] mm.",
                "This toolpath couldn't be made",
            ),
            (
                "Drill: A hole cycle rapid cannot clear the part, fixture or incoming stock. Raise the R or initial plane, or change the setup at [1.25, 2.5, 3.75].",
                "A rapid move would touch stock",
            ),
            (
                "Rough stock (Plan): Rough stock (Pattern) \u{2014} The setup's keep-outs cover all the stock this toolpath would rough. Move a keep-out or exclude this toolpath from it.",
                "This toolpath couldn't be made",
            ),
        ] {
            let info = refusal(&json!({"status":"refused","reason":reason}), "x", &labels);
            assert_eq!(info["title"], title, "{reason}");
        }
    }

    #[test]
    fn pattern_entry_advice_survives_with_or_without_a_location() {
        let advice = "The selected entry rule leaves no approach. Review the entry rule.";
        let labels = DiagnosticLabels::new(None, None);
        for at in [Value::Null, json!({"frame":"setup","xyz":[1.,2.,3.]})] {
            let outcome = json!({"diagnostic":{"code":"entry_blocked","stage":"Pattern","detail":advice,"at":at}});
            let info = refusal(&outcome, chipwise_cam::spec::adaptive::KIND, &labels);
            assert_eq!(info["detail"], advice);
            assert_eq!(info["at"], at);
        }
    }

    #[test]
    fn roughing_entry_refusal_keeps_the_witness_and_offers_stepdown() {
        let at = json!({"frame":"setup","xyz":[81.83,20.0,-0.59]});
        let outcome = json!({"diagnostic":{"code":"entry_blocked","stage":"Linking","at":at}});
        let info = refusal(&outcome, "adaptive", &DiagnosticLabels::new(None, None));
        assert_eq!(info["at"], at);
        assert_eq!(info["actions"][0]["field"], "stepdown");
        assert!(info["detail"].as_str().unwrap().contains("shallower entry"));
    }

    /// A finishing entry refusal points at the depth limit. Nothing it
    /// offers changes the job by itself.
    #[test]
    fn finishing_entry_refusal_keeps_the_witness_and_offers_no_patch() {
        let at = json!({"frame":"setup","xyz":[12.5,-3.25,-8.0]});
        for (block, stock, title, explanation) in [
            (None, None, "No clear approach to the cut", ENTRY_ADVICE),
            (
                Some("boundary"),
                Some(0.2),
                "Entry blocked at the machining boundary",
                "remaining stock outside the selected boundary",
            ),
            (
                Some("withdrawal"),
                None,
                "Retract clearance unverified",
                "0.35 mm of clearance from stock above the flutes",
            ),
            (
                Some("holder"),
                Some(4.25),
                "Entry clearance is unverified",
                "4.25 mm above the tool tip",
            ),
        ] {
            let outcome = json!({"status":"refused","diagnostic":{
                "code":"entry_blocked","stage":"Linking","at":at,"entryBlock":block,
                "stockAboveTipMm":stock,"requiredClearanceMm":0.35,
                "detail":"Incoming stock stands 99 mm above the entry.",
            }});
            let info = refusal(&outcome, "waterline", &DiagnosticLabels::new(None, None));
            assert_eq!(info["code"], "entry_blocked");
            assert_eq!(info["stage"], "Linking");
            assert_eq!(info["title"], title);
            assert_eq!(info["at"], at);
            assert_eq!(info["entryBlock"], json!(block));
            assert_eq!(info["stockAboveTipMm"], json!(stock));
            let detail = info["detail"].as_str().unwrap();
            assert!(detail.contains(explanation), "{info}");
            assert!(!detail.contains("99 mm"), "{info}");
            assert_eq!(
                info["actions"],
                if block == Some("boundary") {
                    json!([{"label":"Review cutting ramps…","field":"allowFinishRamps"}])
                } else {
                    json!([{"label":"Change depth limit…","field":"floorZ"}])
                }
            );
        }
    }

    #[test]
    fn rejected_motion_keeps_exact_pose_and_contact_without_inventing_one() {
        let pose = json!({"frame":"setup","tip":[1,2,-3],"axis":[0,-1,0],
            "points":[[1,-6,-3],[1,2,-3]],"obstacle":"fixture"});
        let contact = json!({"frame":"setup","xyz":[2,-1,-3]});
        let labels = DiagnosticLabels::new(None, None);
        let outcome = json!({"status":"refused","diagnostic":{
            "code":"entry_blocked","entryAttempt":pose,"contactAt":contact,"fixture":"toe clamp"
        }});
        let info = refusal(&outcome, "wrappedPocket", &labels);
        assert_eq!(info["entryAttempt"], pose);
        assert_eq!(info["contactAt"], contact);
        assert_eq!(info["title"], "Approach fails clearance");
        assert!(info["detail"].as_str().unwrap().contains("toe clamp"));
        assert!(
            info["detail"]
                .as_str()
                .unwrap()
                .contains("along the marked approach")
        );

        let mut named = outcome;
        let diagnostic = &mut named["diagnostic"];
        diagnostic["fixture"] = json!("fixture-2");
        diagnostic["fixtureLabel"] = json!("Bridge stop");
        diagnostic["component"] = json!("spindle_nose");
        diagnostic["signedDistanceMm"] = json!(-0.6);
        let hit = refusal(&named, "wrappedPocket", &labels);
        assert_eq!(hit["fixture"], "fixture-2");
        assert_eq!(
            hit["detail"],
            "The spindle nose contacts the fixture “Bridge stop” along the marked approach."
        );
        named["diagnostic"]["signedDistanceMm"] = json!(0.1);
        let gap = refusal(&named, "wrappedPocket", &labels);
        assert!(gap["detail"].as_str().unwrap().contains("falls short"));

        let station = json!({"status":"refused","diagnostic":{
            "code":"entry_blocked","entryAttempt":{
                "frame":"setup","tip":[0,2,-1],"axis":[0,0,1],"obstacle":"stock"
            }
        }});
        let info = refusal(&station, "wrappedPocket", &labels);
        assert_eq!(info["title"], "Entry clearance is unverified");
        assert_eq!(
            info["detail"],
            "Could not verify clearance from the remaining stock at the marked tool position."
        );
        assert!(info.get("contactAt").is_none());

        // Measuring the stock above a tip does not certify that it stopped a move.
        let measured = json!({"status":"refused","diagnostic":{
            "code":"entry_blocked","stockAboveTipMm":2.5
        }});
        let info = refusal(&measured, "wrappedPocket", &labels);
        assert_eq!(info["title"], "No clear approach to the cut");
        assert!(info["detail"].as_str().unwrap().contains("2.50 mm"));
        assert!(!info["detail"].as_str().unwrap().contains("rough"));
        assert!(info.get("entryAttempt").is_none());
        assert!(info.get("contactAt").is_none());
    }

    /// The one-press fix is offered only when the planner proved that a
    /// 2 mm line lead-in plans. Otherwise the lead that fails is named.
    #[test]
    fn wear_lead_refusal_offers_the_line_lead_in_only_when_it_was_proven() {
        let info = |side: Option<&str>, detail: &str, proven: bool| {
            let mut outcome = json!({"status":"refused","diagnostic":{
                "code":"wear_lead","stage":"Linking","leadSide":side,"detail":detail}});
            if proven {
                outcome["diagnostic"]["linearLeadProven"] = json!(true);
            }
            refusal(&outcome, "x", &DiagnosticLabels::new(None, None))
        };
        let proven = info(Some("in"), "A different linear lead-out message.", true);
        assert_eq!(proven["code"], "wear_lead");
        assert_eq!(proven["leadSide"], "in");
        assert_eq!(proven["title"], "Wear needs a straight lead-in");
        assert_eq!(
            proven["actions"],
            json!([
                {"label":"Use line, 2 mm","patch":{"params":{"leadInRadius":0.0,"leadInLine":2.0,"leadInPerpendicular":true}}},
                {"label":"Change compensation…","field":"compensation"},
            ])
        );
        for (side, proven, title, fields) in [
            (
                Some("in"),
                false,
                "Wear needs a straight lead-in",
                vec!["leadInLine", "compensation"],
            ),
            (
                Some("out"),
                true,
                "Wear needs a straight lead-out",
                vec!["leadOutLine", "compensation"],
            ),
            (
                None,
                true,
                "Wear needs a straight lead",
                vec!["compensation"],
            ),
        ] {
            let refusal = info(side, "Wear needs a linear lead-in.", proven);
            assert_eq!(refusal["title"], title);
            assert_eq!(refusal["leadSide"], json!(side));
            let actions = refusal["actions"].as_array().unwrap();
            assert_eq!(
                actions
                    .iter()
                    .map(|action| action["field"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                fields
            );
            assert!(actions.iter().all(|action| action.get("patch").is_none()));
        }
    }

    #[test]
    fn adaptive_clearance_refusal_offers_cutter_and_floor_actions() {
        let at = json!({"frame":"setup","xyz":[48.19,19.82,-13.02]});
        let outcome = json!({"diagnostic":{
            "code":"tool_clearance", "stage":"Clearance", "at":at,
            "detail":"The tool assembly cannot clear the retained part at this point.",
        }});
        let info = refusal(&outcome, "adaptive", &DiagnosticLabels::new(None, None));
        assert_eq!(info["at"], at);
        assert_eq!(info["actions"][0]["field"], "toolId");
        assert_eq!(info["actions"][1]["field"], "targets");
    }

    // A drill that would break through into the vise is refused with the
    // gap that clears it and the tip height that stops short of it.
    #[test]
    fn breakthrough_refusal_offers_parallels_or_a_depth_limit() {
        let labels = DiagnosticLabels::new(None, None);
        let raise = json!({"diagnostic":{
            "code":"breakthrough_fixture", "stage":"Clearance",
            "raiseMm":2.7038, "depthLimitZ":-26.5,
        }});
        let info = refusal(&raise, "x", &labels);
        assert_eq!(info["code"], "breakthrough_fixture");
        assert_eq!(info["title"], "Fixture blocks drill breakthrough");
        assert_eq!(
            info["actions"],
            json!([
                {"label":"Raise on parallels by 2.71 mm…", "field":"underStockClearance"},
                {"label":"Limit drill tip to Z -26.50 mm", "patch":{"params":{"depthZ":-26.5}}},
            ])
        );
        assert!(
            info["detail"]
                .as_str()
                .unwrap()
                .ends_with("Limiting depth can leave the hole incomplete.")
        );

        // An authored fixture in the way cannot be cleared by raising the stock.
        let fixture = json!({"diagnostic":{"code":"breakthrough_fixture","depthLimitZ":-26.5}});
        let info = refusal(&fixture, "x", &labels);
        assert_eq!(info["actions"][0]["field"], "fixtures");
        assert_eq!(info["actions"][1]["patch"]["params"]["depthZ"], -26.5);
    }
}
