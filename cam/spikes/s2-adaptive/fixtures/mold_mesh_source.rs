fn main() -> Result<(), Box<dyn std::error::Error>> {
    let file = std::env::args().nth(1).ok_or("expected STEP file")?;
    let bytes = std::fs::read(&file)?;
    let part = specify_core::part::load_bytes("mold.step", bytes)?;
    let mesh = specify_core::mesh::mesh_with(&part, |face, _| {
        specify_core::mesh::face_mesh(&part, face, 0.04)
    });
    if !mesh["missing"].as_array().is_some_and(Vec::is_empty) {
        return Err(format!("missing faces: {}", mesh["missing"]).into());
    }
    let mesh = serde_json::json!({
        "bbox": mesh["bbox"],
        "indices": mesh["indices"],
        "positions": mesh["positions"],
        "deflection_mm": 0.04,
        "binding": mesh["binding"],
    });
    println!("{}", mesh);
    Ok(())
}
