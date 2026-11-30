//! Run the standard cutter registry on a JSON-lines stream.
use chipwise_engagement::descriptor::{CutterDescriptors, JsonSession};
use serde_json::json;
use std::io::{self, BufRead, Write};

fn main() -> io::Result<()> {
    let mut session = JsonSession::new(CutterDescriptors::default());
    let mut output = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = session
            .handle(&line)
            .unwrap_or_else(|error| json!({ "error": error }));
        serde_json::to_writer(&mut output, &reply)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}
