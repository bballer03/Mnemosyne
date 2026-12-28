//! Fingerprints the code that decides what a cached snapshot contains, so that
//! a snapshot written by a different parser or graph is not reused.

use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

const SOURCES: [&str; 3] = ["src/hprof", "src/graph", "src/snapshot"];

fn main() {
    let mut files = Vec::new();
    for dir in SOURCES {
        println!("cargo:rerun-if-changed={dir}");
        collect(Path::new(dir), &mut files);
    }
    files.sort();

    let mut hasher = DefaultHasher::new();
    // A release can change dependencies (petgraph, say) without changing these files.
    env!("CARGO_PKG_VERSION").hash(&mut hasher);
    for file in files {
        file.hash(&mut hasher);
        fs::read(&file)
            .expect("read engine source")
            .hash(&mut hasher);
    }
    println!(
        "cargo:rustc-env=ENGINE_FINGERPRINT={:016x}",
        hasher.finish()
    );
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read engine source directory") {
        let path = entry.expect("read engine source entry").path();
        if path.is_dir() {
            collect(&path, files);
        } else {
            files.push(path);
        }
    }
}
