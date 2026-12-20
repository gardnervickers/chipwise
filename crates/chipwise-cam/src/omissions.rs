//! A count of rejected pieces says nothing about the fraction of a face
//! finished. Preserve measurements and distinguish proof failures from
//! measured excess even when a band has more than one refusal.
use chipwise_camcore::pipeline::{Omission, OmittedCut, plan_code};
use chipwise_finding::Code;
use serde_json::{Value, json};

fn reason(code: &Code) -> &'static str {
    if code.scope() != plan_code::SCOPE {
        return "clearance was not verified";
    }
    match code.name() {
        plan_code::ENTRY_BLOCKED => "no clear entry was found",
        plan_code::ENTRY_HOLDER => "shank or holder clearance at entry was not verified",
        plan_code::ENTRY_WITHDRAWAL => "withdrawal from the previous cut was not verified",
        plan_code::FINAL_RETRACT => "no clear final retract was found",
        plan_code::STOCK_CLEARANCE => "shank or holder clearance from stock was not verified",
        plan_code::AVOID_ZONE => "the motion entered a protected zone",
        "finish_stock" => "stock exceeded the finishing limit",
        "finish_stock_unresolved" => "stock could not be verified against the finishing limit",
        "machine_travel" => "the motion exceeded machine travel",
        "machine_collision" => "the machine would collide",
        "assembly_contact" => "the tool assembly failed clearance",
        _ => "clearance was not verified",
    }
}

#[derive(Default)]
struct Summary<'a> {
    count: usize,
    sections: usize,
    causes: Vec<(&'a Code, usize)>,
}

impl<'a> Summary<'a> {
    fn add(&mut self, cut: &'a OmittedCut) {
        let count = match cut.scope {
            Omission::Band { left, of } => {
                self.sections += of;
                left
            }
            Omission::Piece => 1,
        };
        self.count += count;
        let mut add = |code: &'a Code, n| {
            if let Some((_, n0)) = self.causes.iter_mut().find(|(other, _)| *other == code) {
                *n0 += n;
            } else {
                self.causes.push((code, n));
            }
        };
        if cut.causes.is_empty() {
            add(&cut.finding.code, count);
        } else {
            for (code, n) in &cut.causes {
                add(code, *n);
            }
        }
    }
}

pub(super) fn cut_sections(count: usize) -> &'static str {
    if count == 1 {
        "cut section"
    } else {
        "cut sections"
    }
}

pub(super) fn omitted_piece_name(cut: &OmittedCut) -> &'static str {
    if cut.interval.is_some() {
        "cut section"
    } else {
        "cut"
    }
}

pub(crate) fn coverage_warning(omitted: &[OmittedCut]) -> Option<String> {
    let mut summary = Summary::default();
    for cut in omitted
        .iter()
        .filter(|cut| matches!(cut.scope, Omission::Band { .. }))
    {
        summary.add(cut);
    }
    let Summary {
        count, sections, ..
    } = summary;
    if count == 0 {
        return None;
    }
    let noun = cut_sections(sections);
    let why = if let [(code, _)] = summary.causes.as_slice() {
        format!("because {}", reason(code))
    } else {
        let causes = summary
            .causes
            .iter()
            .map(|(code, n)| format!("{n} because {}", reason(code)))
            .collect::<Vec<_>>()
            .join(", ");
        format!("({causes})")
    };
    Some(format!("Skipped {count} of {sections} {noun} {why}."))
}

/// Part coordinates remain independent of the display setup. A skipped
/// detail in an already counted band is still available as a named note.
pub(super) fn readout(omitted: &[OmittedCut]) -> Option<Value> {
    let mut cuts = omitted.iter().filter(|cut| !cut.counted_in_band);
    let first = cuts.clone().next()?;
    let mut summary = Summary::default();
    let mut traces = Vec::new();
    for cut in &mut cuts {
        summary.add(cut);
        traces.extend(
            cut.traces
                .iter()
                .take(OmittedCut::MAX_TRACES - traces.len()),
        );
    }
    let causes: Vec<_> = summary
        .causes
        .iter()
        .map(|(code, count)| json!({"code":code, "count":count, "reason":reason(code)}))
        .collect();
    Some(json!({
        "count":summary.count, "causes":causes, "tracesPart":traces,
        "firstReason":super::omission_reason(first),
        "xyzPart":first.at().map(|point| point.to_array()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problems::tests::{band, left_out, no_entry};
    use chipwise_camcore::pipeline::{LinkRefusal, PlanErrorKind};

    #[test]
    fn a_band_counts_its_detailed_pieces_once_and_keeps_independent_cuts() {
        let mut retract = left_out(
            None,
            PlanErrorKind::CollisionUnresolved,
            Some(LinkRefusal::FinalRetract),
            "Exit blocked",
        );
        let mut mixed = band(no_entry(None, None, Some(3.0), "Blocked"), 2, 3);
        mixed.causes = vec![
            (mixed.finding.code.clone(), 1),
            (retract.finding.code.clone(), 1),
        ];
        retract.counted_in_band = true;
        let another = no_entry(None, None, None, "Entry blocked");
        let gaps = readout(&[mixed, retract, another]).unwrap();
        assert_eq!(gaps["count"], 3);
        assert_eq!(gaps["causes"][0]["count"], 2);
        assert_eq!(gaps["causes"][1]["count"], 1);
        assert_eq!(gaps["causes"][1]["code"], "plan.final_retract");
        assert!(gaps["tracesPart"].as_array().unwrap().is_empty());
    }

    #[test]
    fn only_excess_finish_stock_reports_a_limit_violation() {
        let gaps = readout(&[
            left_out(None, PlanErrorKind::ExcessFinishStock, None, "Same words"),
            left_out(
                None,
                PlanErrorKind::FinishStockUnresolved,
                None,
                "Same words",
            ),
            no_entry(None, None, Some(4.0), "Same words"),
        ])
        .unwrap();
        assert_eq!(
            gaps["causes"][0]["reason"],
            "stock exceeded the finishing limit"
        );
        assert_eq!(
            gaps["causes"][1]["reason"],
            "stock could not be verified against the finishing limit"
        );
        assert_eq!(gaps["causes"][2]["reason"], "no clear entry was found");
    }
}
