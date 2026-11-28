//! Finding a display font on the host system.

use macroquad::prelude::*;
use macroquad::text::Font;

/// Looks for a display font on the host system, preferring Impact - the game
/// shipped no bundled font, so its HUD ran on macroquad's built-in bitmap
/// font, which reads as programmer-art placeholder text rather than a title
/// screen. Rather than embed a font file (and its licence) in the binary,
/// this reaches for whatever the OS already has installed and falls back
/// through a couple of plain, widely available sans-serifs before giving up
/// and leaving the built-in font in place.
pub(crate) async fn load_display_font() -> Option<Font> {
    #[cfg(target_os = "windows")]
    const CANDIDATES: &[&str] = &[
        "C:/Windows/Fonts/impact.ttf",
        "C:/Windows/Fonts/arialbd.ttf",
        "C:/Windows/Fonts/segoeuib.ttf",
    ];
    #[cfg(target_os = "macos")]
    const CANDIDATES: &[&str] = &[
        "/System/Library/Fonts/Supplemental/Impact.ttf",
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        "/System/Library/Fonts/Supplemental/Helvetica Neue Bold.ttf",
    ];
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    const CANDIDATES: &[&str] = &[
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    ];

    for path in CANDIDATES {
        if let Ok(font) = load_ttf_font(path).await {
            return Some(font);
        }
    }
    None
}
