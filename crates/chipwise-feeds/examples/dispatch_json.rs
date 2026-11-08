//! JSON-lines host for independent native/WASM differential validation.
//! Each line is {"kind": "operation_name", "input": {...}}.
use std::io::{self, BufRead, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stdin = io::stdin();
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    for line in stdin.lock().lines() {
        let request: serde_json::Value = serde_json::from_str(&line?)?;
        let kind = request["kind"].as_str().ok_or("kind must be a string")?;
        let result = chipwise_feeds::dispatch(kind, &request["input"]);
        serde_json::to_writer(&mut stdout, &result)?;
        writeln!(stdout)?;
    }
    Ok(())
}
