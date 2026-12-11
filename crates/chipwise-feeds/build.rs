use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn collect(path: &Path, paths: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(path).expect("read feeds sources") {
        let path = entry.expect("feeds source entry").path();
        if path.is_dir() {
            collect(&path, paths);
        } else {
            paths.push(path);
        }
    }
}
fn main() {
    let crate_root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap())
        .canonicalize()
        .expect("resolve feeds crate root");
    let root = crate_root.parent().unwrap().parent().unwrap();
    let mut paths = vec![
        root.join("Cargo.toml"),
        root.join("Cargo.lock"),
        crate_root.join("Cargo.toml"),
        crate_root.join("build.rs"),
    ];
    collect(&crate_root.join("src"), &mut paths);
    let trig = root.join("crates/chipwise-trig");
    paths.push(trig.join("Cargo.toml"));
    collect(&trig.join("src"), &mut paths);
    paths.sort();
    let mut hash = Sha256::new();
    for path in paths {
        println!("cargo:rerun-if-changed={}", path.display());
        hash.update(
            path.strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/")
                .as_bytes(),
        );
        hash.update([0]);
        hash.update(fs::read(path).expect("read feeds build input"));
        hash.update([0]);
    }
    println!("cargo:rerun-if-changed=src");
    println!(
        "cargo:rustc-env=CHIPWISE_FEEDS_SOURCE_SHA256={:x}",
        hash.finalize()
    );
}
