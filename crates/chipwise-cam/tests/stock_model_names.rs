//! The application plans on the stock its builder makes (#144). It keeps
//! `StockSnapshot` handles, and names the built-in dexel model only where
//! the default builder is: `engine/stock.rs`. This keeps the type's name
//! from spreading into the application again.
//!
//! Test files may name the model. A file that also holds product code may
//! name it only within its allowance, which covers the default builder and
//! the tests written beside it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path},
};

#[path = "support/literal_counts.rs"]
#[allow(dead_code)]
mod literal_counts;

const NAMES: [&str; 2] = ["DexelStock", "DexelSettings"];

fn is_test_file(path: &Path) -> bool {
    let stem = path.file_stem().and_then(|stem| stem.to_str());
    path.components()
        .any(|part| part == Component::Normal("tests".as_ref()))
        || stem.is_some_and(|stem| stem == "tests" || stem.ends_with("_tests"))
}

/// Whole-word uses of the names outside line comments.
fn mentions(source: &str) -> usize {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .map(|code| {
            NAMES
                .iter()
                .flat_map(|name| code.match_indices(name))
                .filter(|(at, name)| {
                    !code[..*at].ends_with(word) && !code[at + name.len()..].starts_with(word)
                })
                .count()
        })
        .sum()
}

fn scan(root: &Path, dir: &Path, found: &mut BTreeMap<String, usize>) {
    for entry in fs::read_dir(root.join(dir)).unwrap() {
        let path = dir.join(entry.unwrap().file_name());
        if root.join(&path).is_dir() {
            scan(root, &path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") && !is_test_file(&path) {
            let count = mentions(&fs::read_to_string(root.join(&path)).unwrap());
            if count > 0 {
                found.insert(path.to_str().unwrap().replace('\\', "/"), count);
            }
        }
    }
}

#[test]
fn the_built_in_stock_model_is_named_only_where_it_is_built() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = BTreeMap::new();
    for dir in [
        "crates/chipwise/src",
        "crates/chipwise-cam/src",
        "crates/chipwise-cam-server/src",
    ] {
        scan(&root, Path::new(dir), &mut found);
    }
    let allowed =
        serde_json::from_str(include_str!("fixtures/stock-model-names.allow.json")).unwrap();
    literal_counts::check_allowlist(&found, &allowed);
}

#[test]
fn count_whole_names_outside_line_comments() {
    let source = "
        use chipwise_stockview::{DexelSettings, DexelStock}; // DexelStock
        /// A DexelStock in a doc comment.
        fn build() -> DexelStock { MyDexelStock::new(); DexelStockish }
    ";
    assert_eq!(mentions(source), 3);
    assert!(is_test_file(Path::new("crates/a/src/engine/tests/rest.rs")));
    assert!(is_test_file(Path::new("crates/a/src/engine/tests.rs")));
    assert!(is_test_file(Path::new(
        "crates/a/src/engine/params_tests.rs"
    )));
    assert!(!is_test_file(Path::new("crates/a/src/engine/stock.rs")));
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
