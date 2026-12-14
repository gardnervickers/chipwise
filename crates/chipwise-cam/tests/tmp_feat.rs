#[test]
fn tmp_feat() {
    for name in ["profile","step-holes","slots","flip"] {
        let bytes = std::fs::read(format!("../../cam/fixtures/coupons/{name}.step")).unwrap();
        let part = chipwise_cam::analyse_step(&bytes).unwrap();
        for f in part.analysis["features"].as_array().unwrap() {
            eprintln!("FEAT {name} {} {} faces {}", f["family"], f["id"], f["faces"]);
        }
    }
}
