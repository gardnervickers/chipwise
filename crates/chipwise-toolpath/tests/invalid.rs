use std::{collections::BTreeMap, fs, path::Path};

use chipwise_toolpath::{ToolpathDocument, ValidateOptions, ValidationCode};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Expected {
    Validation(Vec<ValidationCode>),
    Decode(String),
}

fn fixtures() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/invalid"
    ))
}

fn load_expectations() -> BTreeMap<String, Expected> {
    let text = fs::read_to_string(fixtures().join("expected.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn invalid_fixtures_report_exact_codes_in_order() {
    let expected_path = fixtures().join("expected.json");
    let expected = load_expectations();

    let mut files: Vec<_> = fs::read_dir(fixtures())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json") && *path != expected_path)
        .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
        .collect();
    files.sort();
    assert_eq!(files, expected.keys().cloned().collect::<Vec<_>>());

    for (file, expected) in expected {
        let text = fs::read_to_string(fixtures().join(&file)).unwrap();
        let decoded = ToolpathDocument::from_json_str(&text);
        match expected {
            Expected::Decode(kind) => {
                assert_eq!(kind, "deserialize_error", "{file}");
                assert!(decoded.is_err(), "{file} unexpectedly decoded");
            }
            Expected::Validation(codes) => {
                let document = decoded.unwrap_or_else(|error| panic!("{file}: {error}"));
                // Supply a 1 mm lever to exercise the orientation allowance.
                let mut opts = ValidateOptions {
                    axis_lever: 1.0,
                    ..ValidateOptions::default()
                };
                if file == "invalid_option.json" {
                    opts.continuity = -1.0;
                }
                let result = document.validate(&opts);
                assert_eq!(result, document.validate(&opts), "{file}");
                let errors = result.unwrap_err();
                let actual: Vec<_> = errors.iter().map(|error| error.code).collect();
                assert_eq!(actual, codes, "{file}: {errors:?}");
            }
        }
    }
}

#[test]
fn every_validation_code_has_a_fixture() {
    let mut exercised = [false; 33];
    for expected in load_expectations().into_values() {
        if let Expected::Validation(codes) = expected {
            for code in codes {
                exercised[code_index(code)] = true;
            }
        }
    }
    assert_eq!(exercised, [true; 33], "missing validation-code fixtures");
}

fn code_index(code: ValidationCode) -> usize {
    // Exhaustive so any new public code also needs an invalid fixture.
    use ValidationCode::*;
    match code {
        EmptyOpId => 0,
        EmptyToolId => 1,
        EmptySpans => 2,
        EmptyMoves => 3,
        TooFewSamples => 4,
        EmptyHoles => 5,
        NonFinite => 6,
        InvalidOption => 7,
        InvalidCurve => 8,
        ZeroLengthMove => 9,
        MoveDiscontinuity => 10,
        SpanTipDiscontinuity => 11,
        SpanAxisDiscontinuity => 12,
        InvalidHoleDepth => 13,
        InvalidHoleRetract => 14,
        MissingCycleParameter => 15,
        ForbiddenCycleParameter => 16,
        InvalidCycleParameter => 17,
        InvalidFeed => 18,
        RapidCuttingFeed => 19,
        PerRevolutionTraverse => 20,
        RapidCycleFeed => 21,
        InvalidClearanceRadius => 22,
        InvalidSpindleRpm => 23,
        InvalidDwell => 24,
        ToolChangeMismatch => 25,
        UnsortedSource => 26,
        DuplicatePose => 27,
        AntipodalAxes => 28,
        TipSpacing => 29,
        AxisSpacing => 30,
        ToleranceExceeded => 31,
        InvalidWearCompensation => 32,
    }
}

#[test]
fn reports_all_problems_in_span_order_with_machining_locations() {
    let document = ToolpathDocument::from_json_str(
        &fs::read_to_string(fixtures().join("ordered_diagnostics.json")).unwrap(),
    )
    .unwrap();
    let errors = document.validate(&ValidateOptions::default()).unwrap_err();
    let sites: Vec<_> = errors
        .iter()
        .map(|error| (error.span, error.item, error.location.map(|p| p.to_array())))
        .collect();
    assert_eq!(
        sites,
        [
            (Some(0), Some(0), Some([0.0, 0.0, 0.0])),
            (Some(0), Some(1), Some([0.0, 1.0, 0.0])),
            (Some(0), Some(1), Some([0.0, 1.0, 0.0])),
            (Some(1), None, None),
            (Some(2), None, Some([0.0, 0.0, 0.0])),
        ]
    );
    assert!(errors[2].to_string().starts_with("Span 1, item 2"));
}
