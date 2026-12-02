use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

#[path = "../../chipwise-cam/tests/support/literal_counts.rs"]
mod literal_counts;

#[derive(Deserialize)]
struct Allowance<'a> {
    file: &'a str,
    literal: &'a str,
    count: usize,
    reason: &'a str,
}

#[test]
fn draft_setting_literals_stay_within_their_documented_allowances() {
    let catalog: serde_json::Value = serde_json::from_str(include_str!(
        "../../../cam/web-next/tests/fixtures/operation-kinds.json"
    ))
    .unwrap();
    let mut settings = BTreeSet::new();
    for kind in catalog.as_array().unwrap() {
        for field in kind["schema"]["fields"].as_array().unwrap() {
            settings.insert(field["key"].as_str().unwrap());
            settings.extend(field["native"].as_str());
        }
    }
    let found = literal_counts::literal_counts(include_str!("../src/draft.rs"), &settings);
    let entries: Vec<Allowance<'_>> =
        serde_json::from_str(include_str!("fixtures/draft-setting-literals.allow.json")).unwrap();
    let mut allowed = BTreeMap::new();
    for entry in entries {
        assert_eq!(entry.file, "crates/chipwise-cam-server/src/draft.rs");
        assert!(!entry.reason.trim().is_empty() && entry.count > 0);
        assert!(
            allowed
                .insert(entry.literal.to_owned(), entry.count)
                .is_none()
        );
    }
    literal_counts::check_allowlist(&found, &allowed);
}
