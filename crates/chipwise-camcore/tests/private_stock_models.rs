//! Strategies and adapters read stock only through
//! `chipwise_stockview::StockView`. A strategy that keeps its own record of
//! stock or of cleared material can disagree with the model every move is
//! judged against (#75, #136). This ratchet lists the types in strategy and
//! adapter crates whose names say they hold stock, a grid or a mask. The
//! allowlist names the ones that are not a stock model: descriptions of a
//! stock query, and the Continuous kernel's bitmap of one level's material,
//! which only proposes moves. A new type either reads the stock view
//! instead or is added here with that case made in review.

use std::{collections::BTreeMap, fs, path::Path};

const WORDS: [&str; 12] = [
    "Stock",
    "Cleared",
    "Removed",
    "Material",
    "Dexel",
    "Voxel",
    "Occup",
    "Bitmap",
    "Lattice",
    "Mask",
    "HeightField",
    "HeightGrid",
];

/// Names of the types `source` defines that match [`WORDS`].
fn types(source: &str) -> Vec<String> {
    source
        .lines()
        .filter_map(|line| {
            let mut words = line
                .split_whitespace()
                .skip_while(|word| word.starts_with("pub"));
            let keyword = words.next()?;
            if !matches!(keyword, "struct" | "enum" | "type" | "union") {
                return None;
            }
            let name: String = words
                .next()?
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            WORDS.iter().any(|word| name.contains(word)).then_some(name)
        })
        .collect()
}

fn scan(root: &Path, dir: &Path, found: &mut BTreeMap<String, Vec<String>>) {
    for entry in fs::read_dir(root.join(dir)).unwrap() {
        let path = dir.join(entry.unwrap().file_name());
        if root.join(&path).is_dir() {
            scan(root, &path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let mut names = types(&fs::read_to_string(root.join(&path)).unwrap());
            if !names.is_empty() {
                names.sort();
                found.insert(path.to_str().unwrap().replace('\\', "/"), names);
            }
        }
    }
}

#[test]
fn strategies_keep_no_stock_model_of_their_own() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = BTreeMap::new();
    for (parent, prefixes) in [
        ("crates", &["chipwise-ops-", "chipwise-adaptive"][..]),
        ("cam/spikes", &[""][..]),
    ] {
        for entry in fs::read_dir(root.join(parent)).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let src = Path::new(parent).join(&name).join("src");
            if prefixes.iter().any(|prefix| name.starts_with(prefix)) && root.join(&src).is_dir() {
                scan(&root, &src, &mut found);
            }
        }
    }
    let allowed: BTreeMap<String, Vec<String>> =
        serde_json::from_str(include_str!("fixtures/stock-types.allow.json")).unwrap();
    let mut problems = Vec::new();
    for (path, names) in &found {
        let known = allowed.get(path).map(Vec::as_slice).unwrap_or_default();
        for name in names.iter().filter(|name| !known.contains(name)) {
            problems.push(format!(
                "{path}: {name} looks like a private stock model; read chipwise_stockview::StockView instead"
            ));
        }
    }
    for (path, names) in &allowed {
        let present = found.get(path).map(Vec::as_slice).unwrap_or_default();
        for name in names.iter().filter(|name| !present.contains(name)) {
            problems.push(format!(
                "{path}: {name} is gone; remove it from the allowlist"
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn stock_type_scan_reads_definitions() {
    let source = "pub(crate) struct ClearedColumns {\n    surface: Vec<f64>,\n}\n\
                  struct Plain;\ntype Mask2<'a> = &'a [bool];\n// struct StockNote;\n";
    assert_eq!(types(source), ["ClearedColumns", "Mask2"]);
}
