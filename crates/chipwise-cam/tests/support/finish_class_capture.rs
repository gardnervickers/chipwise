use std::{fs, path::Path};

use super::*;
use crate::operation_targets::{canonical_kind, rest_kind};

#[test]
fn finish_classification_matches_the_golden() {
    let mut kinds = BTreeSet::from(["", "unknown_kind", "Parallel_finish", "rest "]);
    for strategy in spec::specs() {
        kinds.insert(strategy.native_kind.as_str());
        kinds.extend(strategy.ui_kinds.iter().map(|ui| ui.kind));
        kinds.extend(strategy.client_kinds.iter().map(|client| client.id));
        kinds.extend(strategy.native_display_aliases);
    }
    let roughing = json!({"floor_z": -10, "target_faces": [1]});
    let source = json!({"floor_z": -5});
    let rows = kinds
        .iter()
        .map(|&kind| {
            json!({
                "kind": kind,
                "supportsKind": supports_kind(kind),
                "restKind": rest_kind(kind),
                "canonicalRestKind":
                    canonical_kind(kind).is_some_and(|kind| rest_kind(kind.as_str())),
                "supportedSettings": SETTINGS.iter().copied()
                    .filter(|key| supports_setting(kind, key)).collect::<Vec<_>>(),
                "userGeometry": crate::user_geometry(kind, &source, Some(&roughing)),
                "userGeometryWithoutRoughing": crate::user_geometry(kind, &source, None),
            })
            .to_string()
        })
        .collect::<Vec<_>>()
        .join(",\n    ");
    let count = kinds.len();
    let actual = format!("{{\n  \"caseCount\": {count},\n  \"cases\": [\n    {rows}\n  ]\n}}\n");
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/finish_class_capture.json");
    println!("Captured {count} finish classification cases");
    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        fs::write(&path, &actual).unwrap();
    }
    let expected = fs::read_to_string(&path).unwrap();
    if actual != expected {
        let first_difference = actual
            .split('\n')
            .map(Some)
            .chain(std::iter::once(None))
            .zip(expected.split('\n').map(Some).chain(std::iter::once(None)))
            .position(|(actual, expected)| actual != expected)
            .unwrap();
        panic!(
            "finish classification capture differs from {} at line {}",
            path.display(),
            first_difference + 1
        );
    }
}
