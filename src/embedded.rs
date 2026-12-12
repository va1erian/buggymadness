//! Data built into the executable, deflated at build time by `build.rs` and
//! inflated here when the game reads it.

/// One embedded file, still compressed.
pub struct Embedded(pub &'static [u8]);

/// The file under `assets/` called `$name` (its bare file name), embedded
/// compressed.
macro_rules! embedded {
    ($name:literal) => {
        $crate::embedded::Embedded(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/",
            $name,
            ".deflate"
        )))
    };
}
pub(crate) use embedded;

impl Embedded {
    /// The file's text, inflated.
    pub fn text(&self) -> String {
        let bytes = miniz_oxide::inflate::decompress_to_vec(self.0)
            .expect("embedded data was deflated by build.rs");
        String::from_utf8(bytes).expect("embedded text is UTF-8")
    }
}

#[cfg(test)]
mod tests {
    /// What is embedded is the asset on disk, byte for byte, and smaller.
    #[test]
    fn embedded_files_inflate_to_the_assets() {
        for (packed, path) in [
            (embedded!("buggy.model"), "assets/models/buggy.model"),
            (embedded!("ground.recipe"), "assets/textures/ground.recipe"),
            (embedded!("cave.recipe"), "assets/textures/cave.recipe"),
        ] {
            let original = std::fs::read_to_string(path).unwrap();
            assert_eq!(packed.text(), original, "{path}");
            assert!(packed.0.len() < original.len() / 2, "{path} barely shrank");
        }
    }
}
