use chipwise_cam::analyse_step;
#[test]
fn tmp_holes() {
    let part = analyse_step(&std::fs::read("../../cam/samples/bearing-block.step").unwrap()).unwrap();
    for f in part.analysis["features"].as_array().unwrap() {
        if f["family"] == "holes" { eprintln!("HOLE {}", serde_json::to_string(&f["record"]).unwrap()); }
    }
}
