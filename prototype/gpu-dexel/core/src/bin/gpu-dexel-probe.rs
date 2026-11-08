use std::{io::Read, path::PathBuf};
fn main() {
    let mut args = std::env::args().skip(1);
    let input = args.next();
    let output = args.next().map(PathBuf::from);
    let text = match input {
        Some(path) => std::fs::read_to_string(path).expect("read request"),
        None => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).expect("stdin");
            s
        }
    };
    let request: chipwise_gpu_dexel::Request = serde_json::from_str(&text).expect("request JSON");
    let result = pollster::block_on(chipwise_gpu_dexel::execute(request));
    let report = match result {
        Ok(report) => serde_json::to_string_pretty(&report).unwrap(),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2)
        }
    };
    if let Some(path) = output {
        std::fs::write(path, &report).expect("write report");
    } else {
        println!("{report}");
    }
}
