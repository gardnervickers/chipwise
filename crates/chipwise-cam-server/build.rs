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
    bundle_workbench(root)
}

/// The workbench is TypeScript: esbuild (in the dev shell) bundles it into
/// app.js and app.css under OUT_DIR, which the server embeds.
fn bundle_workbench(root: &std::path::Path) -> io::Result<()> {
    let workbench = root.join("cam/workbench");
    for input in ["src", "contracts", "view", "sim.js", "node_modules", "vendor/npm", "tsconfig.json"] {
        println!("cargo:rerun-if-changed={}", workbench.join(input).display());
    }
    println!("cargo:rerun-if-env-changed=CHIPWISE_ESBUILD");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("workbench");
    let esbuild = env::var_os("CHIPWISE_ESBUILD").unwrap_or_else(|| "esbuild".into());
    let status = Command::new(&esbuild)
        .current_dir(&workbench)
        .args([
            "src/main.tsx",
            "--bundle",
            "--format=esm",
            "--target=es2022",
            "--tsconfig=tsconfig.json",
            "--external:three",
            "--external:./vendor/three.module.min.js",
            "--entry-names=app",
            "--legal-comments=none",
            "--log-level=warning",
        ])
        .arg(format!("--outdir={}", out.display()))
        .status()
        .map_err(|error| {
            io::Error::other(format!(
                "cannot run {}: {error}. Build inside the project dev shell (nix develop), which provides esbuild",
                esbuild.to_string_lossy()
            ))
        })?;
    if !status.success() {
        return Err(io::Error::other("esbuild could not bundle cam/workbench"));
    }
    Ok(())
}
