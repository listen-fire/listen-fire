//! The engine's build identity (`ENGINE_BUILD`, crate::check_cache): a hash
//! of the sources that make a check's answer, so two engines that carry one
//! version string but differ in their code never share a kept check. The
//! optimisation level is not in it: a build for speed and one for size of
//! the same source make the same answers.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let mut hash = Sha256::new();
    let mut part = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    part(std::env::var("CARGO_PKG_VERSION").unwrap_or_default().as_bytes());
    part(std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default().as_bytes());
    // In the workspace the parser and the checker are siblings whose code can
    // change under one version string. A build from the published crates has
    // no siblings: each published version's code is fixed, and the parser's
    // and the checker's own versions name it (crate::check_cache::engine_build).
    for crate_dir in [manifest.clone(), manifest.join("../movement-parser"), manifest.join("../movement-checker")] {
        for file in sources(&crate_dir) {
            println!("cargo:rerun-if-changed={}", file.display());
            let relative = file.strip_prefix(&crate_dir).unwrap_or(&file);
            part(relative.to_string_lossy().as_bytes());
            part(&std::fs::read(&file).expect("a source file reads"));
        }
        // A path that does not exist would make cargo run this every build.
        if crate_dir.join("src").is_dir() {
            println!("cargo:rerun-if-changed={}", crate_dir.join("src").display());
        }
    }
    let lock = manifest.join("../../Cargo.lock");
    if lock.is_file() {
        println!("cargo:rerun-if-changed={}", lock.display());
        part(&std::fs::read(&lock).expect("Cargo.lock reads"));
    }
    let digest = hash.finalize();
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    println!("cargo:rustc-env=LF_ENGINE_BUILD={hex}");
}

/// The crate's `Cargo.toml` and every file under its `src`, in a fixed order.
fn sources(crate_dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let manifest = crate_dir.join("Cargo.toml");
    if manifest.is_file() {
        found.push(manifest);
    }
    walk(&crate_dir.join("src"), &mut found);
    found.sort();
    found
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, found);
        } else {
            found.push(path);
        }
    }
}
