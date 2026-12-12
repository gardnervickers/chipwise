//! User-facing problem records, numerical presentation and repair patches.
use chipwise_camcore::link::PARTIAL_COVERAGE_NOTE;
use chipwise_finding::Severity;
use chipwise_geom::Point3;
use chipwise_toolpath::{MachineEvent, Span};
use serde_json::{Value, json};

use crate::SetupProgram;

impl SetupProgram {
    /// The `kind` of a problem row for cuts the linker left out.
    pub const SKIPPED_CUT_KIND: &str = "skipped_cut";
    /// The `source` of a problem row read from a toolpath's linker comments.
    pub const LINKER_SOURCE: &str = "linker";

    /// One note for each linker comment in this setup's toolpaths that says
    /// cuts were left out: each band of a partial finish with its own count
    /// of cuts, and each piece left out, with its toolpath, its part-frame
    /// place (`xyzPart`) and its reason. The replay shows the stock but not
    /// why, so these inform without blocking. With `to_setup` the text names
    /// the place in setup coordinates, which keeps notes that share a reason
    /// apart; without it the text gives no place.
    pub fn skipped_cuts(&self, to_setup: Option<&dyn Fn([f64; 3]) -> [f64; 3]>) -> Vec<Value> {
        self.toolpaths
            .iter()
            .flat_map(|path| {
                path.spans.iter().filter_map(move |span| {
                    let Span::Event(MachineEvent::Comment(note)) = span else {
                        return None;
                    };
                    let (counts, at, why) = match partial_coverage_note(note) {
                        Some((left, of, at, why)) => (Some((left, of)), at, why),
                        None => {
                            let (at, why) = crate::left_out_note(note)?;
                            (None, at, why)
                        }
                    };
                    let place = at.zip(to_setup).map_or_else(String::new, |(at, to_setup)| {
                        let [x, y, z] = to_setup(at.to_array());
                        format!(" at setup X{x:.3}, Y{y:.3}, Z{z:.3} mm")
                    });
                    let mut row = json!({
                        "kind":Self::SKIPPED_CUT_KIND, "severity":Severity::Note,
                        "source":Self::LINKER_SOURCE, "op":path.op.0,
                    });
                    row["message"] = json!(match counts {
                        Some((left, of)) => format!("{left} of {of} cuts left out{place}: {why}"),
                        None => format!("A cut was left out{place}: {why}"),
                    });
                    if let Some((left, of)) = counts {
                        row["cutsLeft"] = json!(left);
                        row["cutsOf"] = json!(of);
                    }
                    if let Some(at) = at {
                        row["xyzPart"] = json!(at.to_array().map(crate::plan::r));
                    }
                    Some(row)
                })
            })
            .collect()
    }
}

/// The counts, part-frame place and reason of one band's
/// [`PARTIAL_COVERAGE_NOTE`] comment: ` M of N at X Y Z: reason`.
fn partial_coverage_note(note: &str) -> Option<(usize, usize, Option<Point3>, &str)> {
    let (counts, place) = note
        .strip_prefix(PARTIAL_COVERAGE_NOTE)?
        .trim_start()
        .split_once(" at ")?;
    let (left, of) = counts.split_once(" of ")?;
    let (at, why) = crate::located(place)?;
    Some((left.parse().ok()?, of.parse().ok()?, at, why))
}

fn display_mm(value: f64) -> f64 {
    (value * 1000.).round() / 1000. + 0.
}

/// The shared identity of the confirmed stock being reviewed in one setup.
pub fn stock_review(problem: &Value) -> Option<&str> {
    if problem["kind"] == "left" && problem["blocksPost"] == true {
        problem["stockReview"].as_str()
    } else {
        None
    }
}

/// Describe the bounds of a verified residual stock region in work coordinates.
pub fn stock_region_message(
    description: &str,
    feature: Option<&str>,
    [x, y, z]: [f64; 3],
    [width, length, _]: [f64; 3],
    depth: f64,
) -> String {
    let description = description.trim_end_matches('.');
    let location = feature.map_or_else(
        || "Region centred".into(),
        |name| format!("Region near {name} centred"),
    );
    let [x, y, z, width, length, depth] = [x, y, z, width, length, depth].map(display_mm);
    format!(
        "{description}. {location} at X {x}, Y {y}, Z {z} mm, about {width} by {length} mm with up to {depth} mm of confirmed excess."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_camcore::link::LEFT_OUT_NOTE;
    use chipwise_toolpath::{OpId, ToolId, Toolpath, ValidateOptions};

    use crate::ValidatedToolpath;

    const STOCK: &str = "Incoming stock stands 2.0 mm above the tool tip.";
    const HOLDER: &str = "The tool's shank or holder would meet stock.";

    fn comment(text: String) -> Span {
        Span::Event(MachineEvent::Comment(text))
    }

    fn band(counts: &str, at: &str, why: &str) -> Span {
        comment(format!("{PARTIAL_COVERAGE_NOTE} {counts} at {at}: {why}"))
    }

    fn left_out(at: &str, why: &str) -> Span {
        comment(format!("{LEFT_OUT_NOTE} at {at}: {why}"))
    }

    fn counts(row: &Value) -> (Option<u64>, Option<u64>) {
        (row["cutsLeft"].as_u64(), row["cutsOf"].as_u64())
    }

    fn setup(paths: Vec<(&str, Vec<Span>)>) -> SetupProgram {
        SetupProgram {
            setup: "top".into(),
            work_offset: "G54".into(),
            toolpaths: paths
                .into_iter()
                .map(|(op, spans)| {
                    let path = Toolpath {
                        op: OpId(op.into()),
                        tool: ToolId("t".into()),
                        spans,
                        tolerance: Default::default(),
                    };
                    ValidatedToolpath::restore(path, &ValidateOptions::default()).unwrap()
                })
                .collect(),
            allowances: Default::default(),
            authorized_removal: Default::default(),
            rotary_indexes: Default::default(),
            incoming_stock: Default::default(),
            stock_before: Default::default(),
            entry_stock: None,
        }
    }

    /// Every band keeps its own count of cuts and every piece its own place
    /// and reason, as notes of the toolpath that left them out; a cut that
    /// shares a reason with another still names its own place.
    #[test]
    fn each_band_and_piece_left_out_is_its_own_located_note() {
        let program = setup(vec![
            ("rough", vec![comment("Other".into())]),
            (
                "finish",
                vec![
                    band("57 of 281", "1 2 3", STOCK),
                    comment("Other".into()),
                    band("4 of 9", "4 5 6", HOLDER),
                    left_out("10 -20.5 30", STOCK),
                    left_out("11 -20.5 30", STOCK),
                    left_out("12 0 26", HOLDER),
                ],
            ),
        ]);
        let rows = program.skipped_cuts(Some(&|[x, y, z]: [f64; 3]| [x, y, z - 26.0]));
        assert_eq!(rows.len(), 5, "{rows:#?}");
        for row in &rows {
            assert_eq!(row["kind"], SetupProgram::SKIPPED_CUT_KIND);
            assert_eq!(row["source"], SetupProgram::LINKER_SOURCE);
            assert_eq!(row["severity"], json!(Severity::Note));
            assert_eq!(row["op"], "finish");
            assert!(row.get("contact_body").is_none(), "{row}");
        }
        assert_eq!(
            rows[0]["message"],
            format!("57 of 281 cuts left out at setup X1.000, Y2.000, Z-23.000 mm: {STOCK}")
        );
        assert_eq!(rows[0]["xyzPart"], json!([1.0, 2.0, 3.0]));
        // Each band's count stays its own: no sum, no share of the area.
        assert_eq!(counts(&rows[0]), (Some(57), Some(281)));
        assert_eq!(counts(&rows[1]), (Some(4), Some(9)));
        assert_eq!(
            rows[2]["message"],
            format!("A cut was left out at setup X10.000, Y-20.500, Z4.000 mm: {STOCK}")
        );
        assert_eq!(rows[3]["xyzPart"], json!([11.0, -20.5, 30.0]));
        assert_ne!(rows[2]["message"], rows[3]["message"]);
        assert!(rows[4]["message"].as_str().unwrap().ends_with(HOLDER));
        assert!(rows[2..].iter().all(|row| row.get("cutsLeft").is_none()));
    }

    /// A finish that only kept partial coverage has one note per band, and
    /// without the setup frame its text gives no place but the row keeps it.
    #[test]
    fn partial_coverage_alone_is_one_note_per_band() {
        let program = setup(vec![("finish", vec![band("2 of 10", "0 0 -1.5", HOLDER)])]);
        let [row] = program.skipped_cuts(None).try_into().unwrap();
        assert_eq!(row["message"], format!("2 of 10 cuts left out: {HOLDER}"));
        assert_eq!(row["xyzPart"], json!([0.0, 0.0, -1.5]));
        assert_eq!(counts(&row), (Some(2), Some(10)));
    }

    /// Comments that are not left-out notes, or that lack a reason, are no
    /// problem.
    #[test]
    fn unrelated_comments_are_not_skipped_cuts() {
        let program = setup(vec![(
            "finish",
            vec![
                comment("Other".into()),
                comment(format!("{LEFT_OUT_NOTE} somewhere")),
                comment(format!("{PARTIAL_COVERAGE_NOTE} many at 1 2 3: {STOCK}")),
            ],
        )]);
        assert!(program.skipped_cuts(None).is_empty());
    }
}
