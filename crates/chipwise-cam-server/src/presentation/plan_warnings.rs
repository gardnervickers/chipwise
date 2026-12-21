//! Warning ownership is assigned by the planner. Only an operation warning
//! inherits the visibility of a toolpath, even if another line reads the same.
use super::{DiagnosticLabels, Draft, Operation, Value, geometry, issue, json};
use chipwise_cam::{PlanWarning, PlanWarningCode, WarningTarget};

pub(super) fn append(
    notes: &mut Vec<Value>,
    blockers: &[Value],
    draft: &Draft,
    labels: &DiagnosticLabels,
    operations: &[Operation],
    warnings: &[PlanWarning],
) {
    for warning in warnings {
        let message = &warning.message;
        let mut note = match &warning.target {
            WarningTarget::Job => issue("plan", message, json!({})),
            WarningTarget::Operation(id) => {
                if !operations.iter().any(|op| op.id == *id && op.enabled)
                    || draft.is_deleted(id)
                    || blockers
                        .iter()
                        .any(|entry| entry["target"]["op"] == id.as_str())
                    || notes.iter().any(|entry| {
                        entry["kind"] == "leftOut" && entry["target"]["op"] == id.as_str()
                    })
                {
                    continue;
                }
                let name = labels.operation(id).unwrap_or(id);
                issue("operation", &format!("{name}: {message}"), json!({"op":id}))
            }
            WarningTarget::Feature(id)
                if matches!(
                    warning.code,
                    PlanWarningCode::FeatureSkipped | PlanWarningCode::FeatureRoughingLimit
                ) =>
            {
                let kind = if warning.code == PlanWarningCode::FeatureRoughingLimit {
                    "roughing_limit"
                } else {
                    id.split_once(':')
                        .and_then(|(family, _)| geometry::feature_kind(family))
                        .unwrap_or("feature")
                };
                let text = warning
                    .name
                    .as_ref()
                    .map_or_else(|| message.clone(), |name| format!("{name}: {message}"));
                issue(kind, &text, json!({"feature":id, "name":warning.name}))
            }
            WarningTarget::Feature(id) => {
                issue("plan", &warning.to_string(), json!({"feature":id}))
            }
        };
        note["target"]["warningCode"] = json!(warning.code);
        notes.push(note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PlanWarningCode::*;
    use chipwise_cam::spec::OpKind;

    fn project(
        draft: &Draft,
        warnings: &[PlanWarning],
        blockers: &[Value],
        mut notes: Vec<Value>,
    ) -> Vec<Value> {
        let labels = DiagnosticLabels::new(Some(draft), None);
        append(
            &mut notes,
            blockers,
            draft,
            &labels,
            &draft.engine.operations,
            warnings,
        );
        notes
    }

    #[test]
    fn a_disabled_operation_cannot_silence_a_job_or_feature_warning() {
        let mut draft = Draft::new("part.step", "");
        draft.engine.operations.push(Operation {
            id: "holes:1".into(),
            enabled: false,
            ..Operation::new(OpKind::Holes)
        });
        let warnings = [
            PlanWarning::operation(WearCompensation, "holes:1", "same"),
            PlanWarning::feature(FeatureSkipped, "holes:1", "same"),
            PlanWarning::feature(ThreadDepthUnreadable, "holes:1", "same"),
            PlanWarning::job(NoMesh, "holes:1: same"),
        ];
        let notes = project(&draft, &warnings, &[], vec![]);
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[0]["kind"], "hole");
        assert_eq!(notes[1]["text"], notes[2]["text"]);
        let grouped = super::super::group_notes(notes);
        let snapshot = json!({"readiness":{"notes":grouped}});
        let issues = crate::api::collect_issues(&snapshot, None);
        assert_eq!(issues.len(), 1, "{issues:?}");
        let items = issues[0]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["target"]["feature"], "holes:1");
        assert_eq!(items[0]["target"]["warningCode"], "thread_depth_unreadable");
        assert_eq!(items[1]["target"], json!({"warningCode":"no_mesh"}));
    }

    #[test]
    fn roughing_limit_stays_in_the_snapshot_and_out_of_issues() {
        let draft = Draft::new("part.step", "");
        let id = "fillets:4.6";
        let warnings = [
            PlanWarning::feature(FeatureSkipped, id, "An explicit template skip."),
            PlanWarning::feature(FeatureRoughingLimit, id, "Default roughing has a limit."),
        ];
        let notes = project(&draft, &warnings, &[], vec![]);
        let snapshot = json!({"readiness":{"notes":super::super::group_notes(notes)}});
        let forecast = snapshot["readiness"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|note| note["kind"] == "roughing_limit")
            .unwrap();
        assert_eq!(forecast["target"]["feature"], id);
        assert_eq!(forecast["target"]["warningCode"], "feature_roughing_limit");
        assert!(crate::api::collect_issues(&snapshot, None).is_empty());
    }

    #[test]
    fn visibility_and_display_names_follow_the_whole_operation_id() {
        let mut draft = Draft::new("part.step", "");
        let ids = ["finish", "finish: inside", "finish: outside"];
        for id in ids {
            draft.engine.operations.push(Operation {
                id: id.into(),
                enabled: true,
                ..Operation::new(OpKind::FlatFinish)
            });
        }
        let warnings = ids.map(|id| PlanWarning::operation(WearCompensation, id, "Uses G41."));
        let blockers = [json!({"target":{"op":ids[0]}})];
        let omitted = json!({"kind":"leftOut","target":{"op":ids[2]}});
        for name in ["Bore", "Bore: revised"] {
            draft.ops.entry(ids[1].into()).or_default().name = Some(name.into());
            let notes = project(&draft, &warnings, &blockers, vec![omitted.clone()]);
            assert_eq!(notes.len(), 2);
            assert_eq!(notes[1]["target"]["op"], ids[1]);
            assert_eq!(notes[1]["text"], format!("{name}: Uses G41."));
        }
    }
}
