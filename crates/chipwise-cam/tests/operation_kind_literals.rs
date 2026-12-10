use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use chipwise_cam::spec::specs;
#[path = "support/literal_counts.rs"]
mod literal_counts;

fn scan(root: &Path, dir: &Path, kinds: &BTreeSet<&str>, found: &mut BTreeMap<String, usize>) {
    for entry in fs::read_dir(root.join(dir)).unwrap() {
        let path = dir.join(entry.unwrap().file_name());
        if path == Path::new("crates/chipwise-cam/src/engine/spec.rs")
            || path.parent() == Some(Path::new("crates/chipwise-cam/src/engine/spec"))
                && path.extension().is_some_and(|ext| ext == "rs")
        {
            continue;
        }
        if root.join(&path).is_dir() {
            scan(root, &path, kinds, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let source = fs::read_to_string(root.join(&path)).unwrap();
            let count = literal_counts::literal_counts(&source, kinds)
                .values()
                .sum();
            if count > 0 {
                found.insert(path.to_str().unwrap().replace('\\', "/"), count);
            }
        }
    }
}

#[test]
fn kind_literals_outside_strategy_specs_stay_within_their_file_allowance() {
    let mut kinds = BTreeSet::new();
    for spec in specs() {
        kinds.insert(spec.native_kind.as_str());
        kinds.extend(spec.native_display_aliases);
        kinds.extend(spec.ui_kinds.iter().map(|ui| ui.kind));
        kinds.extend(spec.client_kinds.iter().map(|client| client.id));
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = BTreeMap::new();
    for dir in [
        "crates/chipwise/src",
        "crates/chipwise-cam/src",
        "crates/chipwise-cam-server/src",
        "crates/chipwise-report/src",
    ] {
        scan(&root, Path::new(dir), &kinds, &mut found);
    }
    let allowed =
        serde_json::from_str(include_str!("fixtures/operation-kind-literals.allow.json")).unwrap();
    literal_counts::check_allowlist(&found, &allowed);
}

#[test]
fn count_whole_rust_string_literals() {
    let source = r###"
        /* "tap" /* "tap" */ */ // "tap"
        const QUOTE: char = '"';
        const ALSO_QUOTE: char = '\"';
        let strings: &[&'static str] = &[
            "tap", r##"tap"##, "\x74\u{61}p",
            "tap water", "\"tap\"", r#"{"kind": "tap"}"#,
        ];
    "###;
    let watched = BTreeSet::from(["tap"]);
    assert_eq!(
        literal_counts::literal_counts(source, &watched),
        BTreeMap::from([("tap".to_owned(), 3)])
    );
}
