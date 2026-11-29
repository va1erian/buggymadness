//! Deflates every file under `assets/` into `OUT_DIR`, so the executable
//! carries the models and texture recipes compressed - see `src/embedded.rs`.

use std::collections::HashSet;
use std::path::Path;
use std::{env, fs};

fn main() {
    let out = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    // Embedded files are named by their bare file name, so two folders
    // must never hold the same one.
    let mut seen = HashSet::new();
    for dir in ["assets/models", "assets/textures"] {
        println!("cargo:rerun-if-changed={dir}");
        for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{dir}: {e}")) {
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
