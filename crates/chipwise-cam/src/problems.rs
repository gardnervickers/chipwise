//! User-facing problem records, numerical presentation and repair patches.
use chipwise_camcore::pipeline::Omission;
use chipwise_finding::Severity;
use serde_json::{Value, json};

use crate::SetupProgram;

impl SetupProgram {
    /// The `kind` of a problem row for cuts the linker left out.
    pub const SKIPPED_CUT_KIND: &str = "skipped_cut";
    /// The `source` of a problem row for cuts the linker left out.
    pub const LINKER_SOURCE: &str = "linker";

    /// Each partial finish band reports its own count of cut sections.
    /// Each omitted piece reports its toolpath, part-frame location
    /// (`xyzPart`) when known, and reason.
    /// The replay shows the stock but not why, so these inform without
    /// blocking. With `to_setup` the text names the place in setup
    /// coordinates, which keeps notes that share a reason apart; without it
    /// the text gives no place.
    pub fn skipped_cuts(&self, to_setup: Option<&dyn Fn([f64; 3]) -> [f64; 3]>) -> Vec<Value> {
        self.toolpaths
            .iter()
            .flat_map(|path| {
                let omitted = self.omitted.get(&path.op.0).map_or(&[][..], Vec::as_slice);
                omitted.iter().map(move |cut| {
                    let why = crate::omission_reason(cut);
                    let at = cut.at();
                    let place = at.zip(to_setup).map_or_else(String::new, |(at, to_setup)| {
                        let [x, y, z] = to_setup(at.to_array());
                        format!(" at setup X{x:.3}, Y{y:.3}, Z{z:.3} mm")
                    });
                    let mut row = json!({
                        "kind":Self::SKIPPED_CUT_KIND, "severity":Severity::Note,
                        "source":Self::LINKER_SOURCE, "op":path.op.0,
                    });
                    row["message"] = json!(match cut.scope {
                        Omission::Band { left, of } => {
                            format!(
                                "{left} of {of} {} left out{place}: {why}",
                                crate::omissions::cut_sections(of)
                            )
                        }
                        Omission::Piece => format!(
                            "A {} was left out{place}: {why}",
                            crate::omissions::omitted_piece_name(cut)
                        ),
                    });
                    if let Omission::Band { left, of } = cut.scope {
                        row["cutsLeft"] = json!(left);
                        row["cutsOf"] = json!(of);
                    }
                    if let Some(at) = at {
                        row["xyzPart"] = json!(at.to_array().map(crate::plan::r));
                    }
                    row
                })
            })
            .collect()
    }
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
pub(crate) mod tests {
    use super::*;
    use chipwise_camcore::pipeline::{
        EntryBlock, LinkRefusal, OmittedCut, PlanError, PlanErrorKind, Stage,
    };
    use chipwise_geom::Point3;
    use chipwise_toolpath::{MachineEvent, OpId, Span, ValidateOptions};

    use crate::ValidatedToolpath;
    use crate::publication::tests::{path, program};

    const STOCK: &str = "Incoming stock stands 2.0 mm above the tool tip.";
    const HOLDER: &str = "The tool's shank or holder would meet stock.";

    /// A piece the linker left out for `refusal`, placed at `at` when the
    /// refusal had a place, in words `why`.
    pub(crate) fn left_out(
        at: Option<[f64; 3]>,
        kind: PlanErrorKind,
        refusal: Option<LinkRefusal>,
        why: &str,
    ) -> OmittedCut {
        let at = at.map(Point3::from_array);
        let mut error = PlanError::new(&OpId("finish".into()), Stage::Linking, at, kind, why);
        error.link_refusal = refusal;
        OmittedCut::piece(&error)
    }

    /// A piece no entry reaches, what blocks it when known, and the stock
    /// measured above the tip when there is some.
    pub(crate) fn no_entry(
        at: Option<[f64; 3]>,
        block: Option<EntryBlock>,
        stock_above_tip_mm: Option<f64>,
        why: &str,
    ) -> OmittedCut {
        let refusal = LinkRefusal::Entry {
            block,
            stock_above_tip_mm,
        };
        left_out(at, PlanErrorKind::NoAdmissibleEntry, Some(refusal), why)
    }

    /// `cut`'s refusal as the reason a band left out `left` of `of` sections.
    pub(crate) fn band(cut: OmittedCut, left: usize, of: usize) -> OmittedCut {
        OmittedCut {
            scope: Omission::Band { left, of },
            ..cut
        }
    }

    fn comment(text: &str) -> Span {
        Span::Event(MachineEvent::Comment(text.into()))
    }

    fn counts(row: &Value) -> (Option<u64>, Option<u64>) {
        (row["cutsLeft"].as_u64(), row["cutsOf"].as_u64())
    }

    fn setup(paths: Vec<(&str, Vec<Span>, Vec<OmittedCut>)>) -> SetupProgram {
        let mut omitted = std::collections::BTreeMap::new();
        let paths = paths
            .into_iter()
            .map(|(op, spans, cuts)| {
                if !cuts.is_empty() {
                    omitted.insert(op.to_owned(), cuts);
                }
                ValidatedToolpath::restore(path(op, spans), &ValidateOptions::default()).unwrap()
            })
            .collect();
        SetupProgram {
            omitted,
            ..program(paths)
        }
    }

    /// Every band keeps its own section count and every piece its own place
    /// and reason, as notes of the toolpath that left them out; a cut that
    /// shares a reason with another still names its own place.
    #[test]
    fn each_band_and_piece_left_out_is_its_own_located_note() {
        let stock = |at| no_entry(Some(at), None, Some(2.0), STOCK);
        let holder = |at| no_entry(Some(at), Some(EntryBlock::Holder), None, HOLDER);
        let program = setup(vec![
            ("rough", vec![comment("Other")], Vec::new()),
            (
                "finish",
                vec![comment("Other")],
                vec![
                    band(stock([1.0, 2.0, 3.0]), 57, 281),
                    band(holder([4.0, 5.0, 6.0]), 4, 9),
                    stock([10.0, -20.5, 30.0]),
                    stock([11.0, -20.5, 30.0]),
                    holder([12.0, 0.0, 26.0]),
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
            format!(
                "57 of 281 cut sections left out at setup X1.000, Y2.000, Z-23.000 mm: {STOCK}"
            )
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
        let holder = no_entry(
            Some([0.0, 0.0, -1.5]),
            Some(EntryBlock::Holder),
            None,
            HOLDER,
        );
        let program = setup(vec![(
            "finish",
            vec![comment("Other")],
            vec![band(holder, 2, 10)],
        )]);
        let [row] = program.skipped_cuts(None).try_into().unwrap();
        assert_eq!(
            row["message"],
            format!("2 of 10 cut sections left out: {HOLDER}")
        );
        assert_eq!(row["xyzPart"], json!([0.0, 0.0, -1.5]));
        assert_eq!(counts(&row), (Some(2), Some(10)));
    }

    #[test]
    fn split_strokes_report_the_linked_and_omitted_sections_as_sections() {
        use chipwise_camcore::pipeline::OmittedInterval;

        let refusal = no_entry(None, None, None, "No clear entry.");
        let gap = |start, end| OmittedCut {
            counted_in_band: true,
            interval: Some(OmittedInterval {
                piece_index: 0,
                reversed: false,
                start,
                end,
            }),
            ..refusal.clone()
        };

        let cases = [
            // One stroke retains the middle after backing off both ends.
            (
                1,
                vec![gap((0, 0.0), (0, 0.25)), gap((0, 0.75), (1, 0.0))],
                "2 of 3 cut sections",
            ),
            // A stock obstruction splits one of two strokes. Three sections survive.
            (3, vec![gap((0, 0.25), (0, 0.75))], "1 of 4 cut sections"),
        ];
        for (kept, gaps, label) in cases {
            let left = gaps.len();
            let total = kept + left;
            let omitted: Vec<_> = std::iter::once(band(refusal.clone(), left, total))
                .chain(gaps)
                .collect();
            assert_eq!(
                crate::coverage_warning(&omitted).unwrap(),
                format!("Skipped {label} because no clear entry was found.")
            );
            let program = setup(vec![("finish", vec![comment("Other")], omitted)]);
            let rows = program.skipped_cuts(None);
            assert_eq!(rows.len(), left + 1);
            assert_eq!(counts(&rows[0]), (Some(left as u64), Some(total as u64)));
            assert_eq!(
                rows[0]["message"],
                format!("{label} left out: No clear entry.")
            );
            for row in &rows[1..] {
                assert_eq!(
                    row["message"],
                    "A cut section was left out: No clear entry."
                );
                assert_eq!(counts(row), (None, None));
            }
        }
    }

    /// A refusal with no place stays without one: no part-frame point, no
    /// setup place. A piece at the part origin keeps the origin, and the
    /// setup frame turns and moves every place it has, origin included.
    #[test]
    fn an_unplaced_cut_is_not_the_origin_and_each_place_turns_with_the_setup() {
        let why = "No admissible entry, lead-in or link reaches this piece.";
        let program = setup(vec![(
            "finish",
            vec![comment("Other")],
            vec![
                no_entry(None, None, None, why),
                no_entry(Some([0.0; 3]), None, None, why),
                no_entry(Some([10.0, 0.0, 5.0]), None, None, why),
            ],
        )]);
        // A quarter turn about Z, then 100 mm along X and 26 mm down.
        let turned = |[x, y, z]: [f64; 3]| [100.0 - y, x, z - 26.0];
        let rows = program.skipped_cuts(Some(&turned));
        assert_eq!(rows.len(), 3, "{rows:#?}");
        assert!(rows[0].get("xyzPart").is_none(), "{}", rows[0]);
        assert_eq!(rows[0]["message"], format!("A cut was left out: {why}"));
        assert_eq!(rows[1]["xyzPart"], json!([0.0, 0.0, 0.0]));
        assert_eq!(
            rows[1]["message"],
            format!("A cut was left out at setup X100.000, Y0.000, Z-26.000 mm: {why}")
        );
        assert_eq!(rows[2]["xyzPart"], json!([10.0, 0.0, 5.0]));
        assert_eq!(
            rows[2]["message"],
            format!("A cut was left out at setup X100.000, Y10.000, Z-21.000 mm: {why}")
        );
    }

    /// Comments are never evidence: ones worded exactly as the linker once
    /// wrote its notes make no problem.
    #[test]
    fn comments_are_not_skipped_cuts() {
        let program = setup(vec![
            (
                "finish",
                vec![
                    comment("Other"),
                    comment("Cut left out at 1 2 3: No admissible entry reaches this piece."),
                    comment(&format!(
                        "Partial surface coverage 1 of 2 at 0 0 0: {STOCK}"
                    )),
                ],
                Vec::new(),
            ),
            ("rough", vec![comment("Other")], Vec::new()),
        ]);
        assert!(program.skipped_cuts(None).is_empty());
    }
}
