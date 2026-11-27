use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

fn collect(path: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            collect(&entry?.path(), files)?;
        }
    } else {
        files.push(path.to_owned());
    }
    Ok(())
}

fn packages(directory: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    // Track package additions and changes to manifests, including new build scripts.
    println!("cargo:rerun-if-changed={}", directory.display());
    for entry in fs::read_dir(directory)? {
        let package = entry?.path();
        if !package.join("Cargo.toml").is_file() {
            continue;
        }
        for name in ["Cargo.toml", "build.rs", "src", "schema"] {
            let path = package.join(name);
            if path.exists() {
                collect(&path, files)?;
            }
        }
        let children = package.join("crates");
        if children.is_dir() {
            packages(&children, files)?;
        }
    }
    Ok(())
}

fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

fn main() -> io::Result<()> {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest_dir.parent().unwrap().parent().unwrap();
    let mut files = Vec::new();
    for path in [
        "Cargo.toml",
        "Cargo.lock",
        "cam/tools/default-library.json",
        "cam/upstream-sources.json",
        "mymill_feeds/profiles/machines",
    ] {
        let path = root.join(path);
        println!("cargo:rerun-if-changed={}", path.display());
        collect(&path, &mut files)?;
    }
    packages(&root.join("crates"), &mut files)?;
    packages(&root.join("cam/vendor"), &mut files)?;
    files.sort();

    let mut hash = Sha256::new();
    for path in files {
        let key = path.strip_prefix(root).unwrap().to_str().unwrap();
        field(&mut hash, key.replace('\\', "/").as_bytes());
        field(&mut hash, &fs::read(path)?);
    }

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
