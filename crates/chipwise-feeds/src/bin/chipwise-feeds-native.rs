//! Versioned, bounded JSON-lines host for Fusion's native feeds adapter.
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Drain exactly one frame, including oversized frames, so a bad request cannot
/// consume the following request or grow the input buffer without a bound.
fn read_frame(reader: &mut impl BufRead, frame: &mut Vec<u8>) -> io::Result<Option<bool>> {
    frame.clear();
    let mut oversized = false;
    let mut saw_bytes = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(saw_bytes.then_some(oversized));
        }
        saw_bytes = true;
        let newline = available.iter().position(|byte| *byte == b'\n');
        let length = newline.map_or(available.len(), |index| index + 1);
        if !oversized {
            if frame.len().saturating_add(length) > MAX_FRAME_BYTES {
                oversized = true;
                frame.clear();
            } else {
                frame.extend_from_slice(&available[..length]);
            }
        }
        reader.consume(length);
        if newline.is_some() {
            return Ok(Some(oversized));
        }
    }
}

fn protocol_error(id: Value, message: &str) -> Value {
    json!({"id":id,"ok":false,"error":{"type":"ProtocolError","message":message}})
}

fn answer(frame: &[u8], oversized: bool) -> Value {
    if oversized {
        return protocol_error(Value::Null, "request exceeds the 16 MiB frame limit");
    }
    let request = match serde_json::from_slice::<Value>(frame) {
        Ok(request) => request,
        Err(_) => {
            return protocol_error(Value::Null, "request must be valid JSON encoded as UTF-8")
        }
    };
    let id = request
        .get("id")
        .filter(|id| id.is_u64())
        .cloned()
        .unwrap_or(Value::Null);
    let (Some(kind), Some(input)) = (
        request.get("kind").and_then(Value::as_str),
        request.get("input").filter(|input| input.is_object()),
    ) else {
        return protocol_error(id, "expected integer id, string kind and object input");
    };
    if id.is_null() {
        return protocol_error(id, "expected integer id, string kind and object input");
    }
    // The calculator has no mutable request state. Contain unexpected failures
    // at its process boundary while retaining diagnostics on stderr.
    let mut response = std::panic::catch_unwind(|| chipwise_feeds::dispatch(kind, input))
        .unwrap_or_else(|_| {
            json!({"ok":false,"error":{"type":"InternalError",
            "message":"native feeds calculation panicked"}})
        });
    response["id"] = id;
    response
}

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdin = stdin.lock();
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    writeln!(
        stdout,
        "{}",
        json!({"protocol":"chipwise-feeds-jsonl-v1",
        "version":env!("CARGO_PKG_VERSION"),
        "source_sha256":env!("CHIPWISE_FEEDS_SOURCE_SHA256")})
    )?;
    stdout.flush()?;
    let mut frame = Vec::new();
    while let Some(oversized) = read_frame(&mut stdin, &mut frame)? {
        serde_json::to_writer(&mut stdout, &answer(&frame, oversized))?;
        writeln!(stdout)?;
        stdout.flush()?;
    }
    Ok(())
}
