//! The operation catalog served to clients is pinned byte for byte.

use std::path::Path;

#[test]
fn operation_catalog_matches_the_golden() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/operation_catalog.json");
    let actual = serde_json::to_string_pretty(&chipwise_cam::operation_catalog()).unwrap() + "\n";
    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        std::fs::write(&path, &actual).unwrap();
    }
    let expected = std::fs::read_to_string(&path).unwrap();
    assert!(
        actual == expected,
        "operation catalog changed; diff against {}",
        path.display()
    );
}
