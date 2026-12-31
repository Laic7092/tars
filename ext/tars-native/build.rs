use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn find_data_dir(start: &Path) -> Option<PathBuf> {
    let mut current = start.to_path_buf();
    loop {
        let candidate = current.join("node_modules/@earendil-works/pi-ai/dist/providers/data");
        if candidate.is_dir() {
            return Some(candidate);
        }
        if !current.pop() {
            return None;
        }
    }
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=TARS_PI_AI_DATA");
    let dir = env::var("TARS_PI_AI_DATA")
        .ok()
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .or_else(|| find_data_dir(&manifest))
        .or_else(|| env::current_dir().ok().and_then(|cwd| find_data_dir(&cwd)))
        .unwrap_or_else(|| {
            panic!(
                "pi-ai provider data not found; run `bun install` in the project root (dependency @earendil-works/pi-ai) or set TARS_PI_AI_DATA"
            )
        });
    let mut ancestor = Some(manifest.as_path());
    while let Some(current) = ancestor {
        for name in ["package.json", "bun.lock", "bun.lockb"] {
            let tracked = current.join(name);
            if tracked.is_file() {
                println!("cargo:rerun-if-changed={}", tracked.display());
            }
        }
        ancestor = current.parent();
    }
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<(String, PathBuf)> = fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|e| e.path()))
                .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
                .filter_map(|path| {
                    let stem = path.file_stem()?.to_str()?.to_owned();
                    Some((stem, path))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    if files.is_empty() {
        panic!("pi-ai provider data directory is empty: {}", dir.display());
    }
    let mut source = String::from("pub const EMBEDDED_CATALOG: &[(&str, &str)] = &[\n");
    for (stem, path) in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        let rendered = path.to_string_lossy().replace('\\', "/");
        source.push_str(&format!("    ({stem:?}, include_str!({rendered:?})),\n"));
    }
    source.push_str("];\n");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("embedded_catalog.rs");
    fs::write(out, source).unwrap();
}
