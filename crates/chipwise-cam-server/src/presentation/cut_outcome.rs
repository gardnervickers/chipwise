//! Project a resolved stop or a retained omission only where its source
//! exists. The sheet, inspector and post all use the same descriptions.

use chipwise::strategy::pipeline::OmittedCut;
use chipwise_cam::intent::ExteriorStop;
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) fn exterior_text(stop: ExteriorStop) -> String {
    let z = stop.tip_z();
    if stop.vise_limited() {
        format!(
            "Vise limits the exterior floor to Z{:.3} mm in the operation frame (requested Z{:.3} mm, before {:.3} mm bottom allowance). Exterior tip target Z{z:.3} mm. Review grip depth and clearance in Workholding.",
            stop.floor, stop.requested_floor, stop.bottom_allowance,
        )
    } else {
        format!(
            "Exterior floor Z{:.3} mm in the operation frame with {:.3} mm bottom allowance. Exterior tip target Z{z:.3} mm.",
            stop.floor, stop.bottom_allowance,
        )
    }
}

/// A band already includes its details in its count. Keep every known
/// directed interval separately, including details without their own trace.
/// Piece numbers belong to the source batch, not to the display order or NC.
pub(crate) fn intervals(cuts: &[OmittedCut]) -> Vec<Value> {
    cuts.iter().filter_map(|cut| {
        let interval = cut.interval?;
        let direction = if interval.reversed { "reversed" } else { "forward" };
        let (start, from) = interval.start;
        let (end, to) = interval.end;
        let code = &cut.finding.code;
        let at = cut.at().map(|p| p.to_array());
        let place = at.map(|[x,y,z]| format!(" near part X{x:.3}, Y{y:.3}, Z{z:.3} mm")).unwrap_or_default();
        let why = cut.finding.detail.as_deref().unwrap_or(code.as_str());
        Some(json!({
            "piece":interval.piece_index, "reversed":interval.reversed,
            "start":interval.start, "end":interval.end, "code":code, "xyzPart":at,
            "text":format!("Piece {} {direction}, curve {start} at {from} to curve {end} at {to}{place}. {why}",interval.piece_index)
        }))
    }).collect()
}

/// Use the producer's counts and typed causes. A witness can be an entry
/// obstruction. A sampled position on a cut is a different observation.
pub(crate) fn omitted_text(gaps: &Value) -> Option<String> {
    let n = gaps["count"].as_u64().filter(|n| *n > 0)?;
    let causes = match gaps["causes"].as_array()?.as_slice() {
        [only] => format!(" because {}", only["reason"].as_str()?),
        [] => String::new(),
        rows => {
            let list = rows
                .iter()
                .filter_map(|cause| {
                    Some(format!(
                        "{} because {}",
                        cause["count"].as_u64()?,
                        cause["reason"].as_str()?
                    ))
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!(" ({list})")
        }
    };
    let noun = if n == 1 { "section" } else { "sections" };
    let mut text = format!("{n} cut {noun} omitted{causes}.");
    if let Some(detail) = gaps["firstReason"].as_str().filter(|s| !s.is_empty()) {
        text.push(' ');
        text.push_str(detail);
    }
    if let Ok([x, y, z]) = <[f64; 3]>::deserialize(&gaps["tracesPart"][0]["tips"][0]) {
        text.push_str(&format!(
            " Sample on an omitted cut at part X{x:.3}, Y{y:.3}, Z{z:.3} mm."
        ));
    }
    Some(text)
}

#[test]
fn directed_stations_survive_band_counting_even_without_a_trace() {
    use chipwise::strategy::pipeline::{OmittedInterval, PlanError, PlanErrorKind, Stage};
    use chipwise_toolpath::OpId;
    let band = OmittedCut::piece(&PlanError::new(
        &OpId("finish".into()),
        Stage::Linking,
        None,
        PlanErrorKind::CollisionUnresolved,
        "Blocked run.",
    ));
    let mut cut = band.clone();
    cut.counted_in_band = true;
    cut.interval = Some(OmittedInterval {
        piece_index: 7,
        reversed: true,
        start: (1, 0.375),
        end: (2, 0.0),
    });
    let rows = intervals(&[band, cut]);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["piece"], 7);
    assert_eq!(row["reversed"], true);
    assert_eq!(row["start"], json!([1, 0.375]));
    assert_eq!(row["end"], json!([2, 0.0]));
    assert!(row["xyzPart"].is_null());
    assert!(row["text"].as_str().unwrap().contains("Piece 7 reversed"));
}
