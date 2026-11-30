//! Deflates every file under `assets/` into `OUT_DIR`, so the executable
//! carries the models and texture recipes compressed - see `src/embedded.rs`.

use std::collections::HashSet;
use std::path::Path;
use std::{env, fs};

fn main() {
    let out = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    // The Android package lives in `android/` and shares this script, so the
    // assets are found from wherever the manifest is, here or one level up.
    let manifest = env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let root = [Path::new(&manifest), &Path::new(&manifest).join("..")]
        .into_iter()
        .find(|dir| dir.join("assets/models").is_dir())
        .expect("assets/models next to the manifest or above it")
        .to_path_buf();
    // Embedded files are named by their bare file name, so two folders
    // must never hold the same one.
    let mut seen = HashSet::new();
    for name in ["models", "textures"] {
        let dir = &root.join("assets").join(name);
        println!("cargo:rerun-if-changed={}", dir.display());
        for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.expect("readable directory entry").path();
            if !path.is_file() {
                continue;
            }
            println!("cargo:rerun-if-changed={}", path.display());
            let data = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let packed = miniz_oxide::deflate::compress_to_vec(&data, 10);
            let name = path.file_name().expect("a file name").to_string_lossy();
            assert!(
                seen.insert(name.to_string()),
                "two assets are called `{name}`: embedded files need unique names"
            );
            fs::write(Path::new(&out).join(format!("{name}.deflate")), packed)
                .expect("OUT_DIR is writable");
        }
    }
}
