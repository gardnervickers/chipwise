fn main() -> Result<(), String> {
    let path = std::env::args()
        .nth(1)
        .ok_or("Pass shared oracle fixtures.json")?;
    let input = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    println!(
        "{}",
        pollster::block_on(chipwise_cubecl_eval::run_suite_json(&input))?
    );
    Ok(())
}
