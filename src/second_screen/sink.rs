//! Where the second screen's pixels go: the Android surface, or nowhere.

/// The pixel size of the second display, if one is showing the game.
pub(super) fn display_size() -> Option<(f32, f32)> {
    #[cfg(target_os = "android")]
    {
        super::android::size().map(|(w, h)| (w as f32, h as f32))
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

/// Which window the sink last had, so a new one is drawn on afresh.
pub(super) fn generation() -> u32 {
    #[cfg(target_os = "android")]
    return super::android::generation();
    #[cfg(not(target_os = "android"))]
    0
}

/// Shows an RGBA frame, top row first.
pub(super) fn submit(_width: u32, _height: u32, _rgba: &[u8]) {
    #[cfg(target_os = "android")]
    super::android::submit(_width, _height, _rgba);
}
