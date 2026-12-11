//! Planner and geometry code takes transcendental functions from
//! chipwise-trig, because the standard `f64` methods give platform-dependent
//! last bits. Existing calls are allowed per file and may only shrink.

use std::{collections::BTreeMap, fs, path::Path};

const METHODS: [&str; 15] = [
    ".sin(",
    ".cos(",
    ".sin_cos(",
    ".tan(",
    ".asin(",
    ".acos(",
    ".atan(",
    ".atan2(",
    ".hypot(",
    ".exp(",
    ".ln(",
    ".log2(",
    ".log10(",
    ".powf(",
    ".cbrt(",
];

fn count(source: &str) -> usize {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .map(|line| {
            METHODS
                .iter()
                .map(|method| line.matches(method).count())
                .sum::<usize>()
        })
        .sum()
}

fn scan(root: &Path, dir: &Path, found: &mut BTreeMap<String, usize>) {
    for entry in fs::read_dir(root.join(dir)).unwrap() {
        let path = dir.join(entry.unwrap().file_name());
        if root.join(&path).is_dir() {
            scan(root, &path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let calls = count(&fs::read_to_string(root.join(&path)).unwrap());
            if calls > 0 {
                found.insert(path.to_str().unwrap().replace('\\', "/"), calls);
            }
        }
    }
}

#[test]
fn standard_transcendental_calls_only_shrink() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = BTreeMap::new();
    for crate_dir in fs::read_dir(root.join("crates")).unwrap() {
        let name = crate_dir.unwrap().file_name().into_string().unwrap();
        let src = Path::new("crates").join(&name).join("src");
        if (name == "chipwise" || name.starts_with("chipwise-"))
            && name != "chipwise-trig"
            && root.join(&src).is_dir()
        {
            scan(&root, &src, &mut found);
        }
    }
    let allowed: BTreeMap<String, usize> =
        serde_json::from_str(include_str!("fixtures/std-trig-calls.allow.json")).unwrap();
    let mut problems = Vec::new();
    for (path, &calls) in &found {
        match allowed.get(path) {
            None => problems.push(format!("{path}: {calls} new calls; use chipwise_trig")),
            Some(&limit) if calls > limit => problems.push(format!(
                "{path}: {calls} calls, allowed {limit}; use chipwise_trig"
            )),
            Some(&limit) if calls < limit => problems.push(format!(
                "{path}: {calls} calls, allowed {limit}; shrink the allowlist"
            )),
            _ => {}
        }
    }
    for path in allowed.keys().filter(|path| !found.contains_key(*path)) {
        problems.push(format!(
            "{path}: no calls left; remove it from the allowlist"
        ));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
