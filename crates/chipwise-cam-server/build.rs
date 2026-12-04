#[path = "src/build_fingerprint.rs"]
mod build_fingerprint;

use build_fingerprint::{field, source_fingerprint};
use sha2::Digest;
use std::{env, io, path::PathBuf, process::Command};

fn main() -> io::Result<()> {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest_dir.parent().unwrap().parent().unwrap();
    let prepared_native = env::var_os("CARGO_FEATURE_PREPARED_NATIVE").is_some();
    let mut hash = source_fingerprint(root, prepared_native, |path| {
        println!("cargo:rerun-if-changed={}", path.display());
    })?;

    // Separate builds with different compiler versions, targets or optimization options.
    let rustc = Command::new(env::var_os("RUSTC").unwrap())
        .arg("-vV")
        .output()?;
    if !rustc.status.success() {
        return Err(io::Error::other(
            "rustc -vV did not report a compiler version",
        ));
    }
    field(&mut hash, &rustc.stdout);
    for key in [
        "CARGO_FEATURE_PREPARED_NATIVE",
        "HOST",
        "TARGET",
        "CARGO_CFG_TARGET_FEATURE",
        "PROFILE",
        "OPT_LEVEL",
        "DEBUG",
        "CARGO_ENCODED_RUSTFLAGS",
    ] {
        field(&mut hash, key.as_bytes());
        field(&mut hash, env::var(key).unwrap_or_default().as_bytes());
    }
    println!(
        "cargo:rustc-env=CHIPWISE_CAM_BUILD_FINGERPRINT={:x}",
        hash.finalize()
    );
    Ok(())
}
