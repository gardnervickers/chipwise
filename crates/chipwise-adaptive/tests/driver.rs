use std::process::Command;

#[test]
fn research_driver_requires_an_explicit_method() {
    let mut driver = Command::new(env!("CARGO_BIN_EXE_adaptive-drv"));
    driver.arg("tests/fixtures/boss-lobes.level.txt");
    let bare = driver.output().unwrap();
    assert_eq!(bare.status.code(), Some(2));
    assert!(bare.stdout.is_empty());
    assert!(String::from_utf8_lossy(&bare.stderr).contains("--continuous"));

    let named = driver.arg("--continuous").output().unwrap();
    assert!(
        named.status.success(),
        "{}",
        String::from_utf8_lossy(&named.stderr)
    );
    assert!(String::from_utf8_lossy(&named.stdout).contains("\"paths\":[{"));
}
