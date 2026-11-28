//! Finding the interface's two fonts on the host system.

use macroquad::prelude::*;
use macroquad::text::Font;

use crate::hud::Fonts;

/// Loads the display font for titles and big numbers, and a plain body font
/// for everything else - see [`Fonts`].
pub(crate) async fn load_fonts() -> Fonts {
    Fonts {
        display: load_display_font().await,
        body: load_body_font().await,
    }
}

/// Looks for a display font on the host system, preferring Impact - the game
/// shipped no bundled font, so its HUD ran on macroquad's built-in bitmap
/// font, which reads as programmer-art placeholder text rather than a title
/// screen. Rather than embed a font file (and its licence) in the binary,
/// this reaches for whatever the OS already has installed and falls back
/// through a couple of plain, widely available sans-serifs before giving up
/// and leaving the built-in font in place.
async fn load_display_font() -> Option<Font> {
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
    // Roboto, in its older static and newer variable builds.
    #[cfg(target_os = "android")]
    const CANDIDATES: &[&str] = &[
        "/system/fonts/Roboto-Black.ttf",
        "/system/fonts/Roboto-Bold.ttf",
        "/system/fonts/RobotoStatic-Regular.ttf",
        "/system/fonts/Roboto-Regular.ttf",
    ];
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "android")))]
    const CANDIDATES: &[&str] = &[
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    ];
    first_loadable(CANDIDATES).await
}

/// Looks for a plain sans-serif for body text, preferring Arial. Impact is a
/// headline face - condensed and heavy, it turns a line of key bindings or a
/// loading stage into a dark smudge at small sizes - so help text, labels
/// and readouts get something built for reading instead.
async fn load_body_font() -> Option<Font> {
    #[cfg(target_os = "windows")]
    const CANDIDATES: &[&str] = &[
        "C:/Windows/Fonts/arial.ttf",
        "C:/Windows/Fonts/segoeui.ttf",
        "C:/Windows/Fonts/tahoma.ttf",
    ];
    #[cfg(target_os = "macos")]
    const CANDIDATES: &[&str] = &[
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/Library/Fonts/Arial.ttf",
        "/System/Library/Fonts/Supplemental/Verdana.ttf",
    ];
    #[cfg(target_os = "android")]
    const CANDIDATES: &[&str] = &[
        "/system/fonts/RobotoStatic-Regular.ttf",
        "/system/fonts/Roboto-Regular.ttf",
        "/system/fonts/DroidSans.ttf",
    ];
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "android")))]
    const CANDIDATES: &[&str] = &[
        "/usr/share/fonts/truetype/msttcorefonts/Arial.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
    ];
    first_loadable(CANDIDATES).await
}

async fn first_loadable(candidates: &[&str]) -> Option<Font> {
    for path in candidates {
        // Read straight off the filesystem: macroquad's own loader looks in
        // the APK's assets on Android, not at system paths.
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if let Ok(font) = load_ttf_font_from_bytes(&bytes) {
            return Some(font);
        }
    }
    None
}
