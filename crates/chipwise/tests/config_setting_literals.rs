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
fn config_setting_literals_stay_within_their_documented_allowances() {
    let settings: BTreeSet<&str> =
        include_str!("../../chipwise-cam-server/tests/fixtures/operation-kind-names.txt")
            .lines()
            .filter_map(|line| line.strip_prefix("setting "))
            .collect();
    let found = literal_counts::literal_counts(include_str!("../src/config.rs"), &settings);
    let entries: Vec<Allowance<'_>> =
        serde_json::from_str(include_str!("fixtures/config-setting-literals.allow.json")).unwrap();
    let mut allowed = BTreeMap::new();
    for entry in entries {
        assert_eq!(entry.file, "crates/chipwise/src/config.rs");
        assert!(!entry.reason.trim().is_empty() && entry.count > 0);
        assert!(
            allowed
                .insert(entry.literal.to_owned(), entry.count)
                .is_none()
        );
    }
    literal_counts::check_allowlist(&found, &allowed);
}
