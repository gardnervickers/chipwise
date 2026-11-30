//! Build inputs that affect the checked plan cache and its embedded catalogs.

use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const REPOSITORY_INPUTS: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "cam/tools/default-library.json",
    "cam/upstream-sources.json",
    // Machines are embedded directly. Other profile and data files are
    // inputs to the embedded feeds tables under chipwise-feeds/src.
    "mymill_feeds/profiles",
    "mymill_feeds/data",
];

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

fn packages(
    directory: &Path,
    files: &mut Vec<PathBuf>,
    watch: &mut impl FnMut(&Path),
) -> io::Result<()> {
    // Track package additions and changes to manifests, including new build scripts.
    watch(directory);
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
            packages(&children, files, watch)?;
        }
    }
    Ok(())
}

pub(crate) fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

pub(crate) fn source_fingerprint(root: &Path, mut watch: impl FnMut(&Path)) -> io::Result<Sha256> {
    let mut files = Vec::new();
    for relative in REPOSITORY_INPUTS {
        let path = root.join(relative);
        watch(&path);
        collect(&path, &mut files)?;
    }
    packages(&root.join("crates"), &mut files, &mut watch)?;
    packages(&root.join("cam/vendor"), &mut files, &mut watch)?;
    files.sort_unstable();

    let mut hash = Sha256::new();
    for path in files {
        let key = path.strip_prefix(root).unwrap().to_str().unwrap();
        field(&mut hash, key.replace('\\', "/").as_bytes());
        field(&mut hash, &fs::read(path)?);
    }
    Ok(hash)
}
