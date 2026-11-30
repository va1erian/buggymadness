//! The Android second screen: an `ANativeWindow` over the surface of the
//! `Presentation` on the other display, written to by the CPU.
//!
//! The activity (`android/java/MainActivity.java`) hands the surface over
//! through the two JNI functions below as it comes and goes. The game thread
//! then locks it, copies a frame in and posts it - no GL on that surface, so
//! it cannot disturb the game's own context.

// JNI finds native methods by exact symbol name, so these names cannot be snake case.
#![allow(non_snake_case)]

use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard};

/// `WINDOW_FORMAT_RGBA_8888`.
const RGBA_8888: i32 = 1;

#[repr(C)]
struct Buffer {
    width: i32,
    height: i32,
    stride: i32,
    format: i32,
    bits: *mut u8,
    reserved: [u32; 6],
}

#[link(name = "android")]
extern "C" {
    fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut c_void;
    fn ANativeWindow_release(window: *mut c_void);
    fn ANativeWindow_setBuffersGeometry(window: *mut c_void, w: i32, h: i32, format: i32) -> i32;
    fn ANativeWindow_lock(window: *mut c_void, out: *mut Buffer, bounds: *mut c_void) -> i32;
    fn ANativeWindow_unlockAndPost(window: *mut c_void) -> i32;
}

struct Window {
    handle: *mut c_void,
    /// The display's size in pixels.
    size: (i32, i32),
    /// The size buffers were last requested at.
    buffers: (i32, i32),
}

// The handle is only used while the mutex is held.
unsafe impl Send for Window {}

static WINDOW: Mutex<Option<Window>> = Mutex::new(None);

fn window() -> MutexGuard<'static, Option<Window>> {
    WINDOW.lock().unwrap_or_else(|e| e.into_inner())
}

/// The display's size in pixels, once its surface exists.
pub(super) fn size() -> Option<(i32, i32)> {
    window().as_ref().map(|w| w.size)
}

/// Copies `rgba` (bottom row first) onto the window, top row first.
pub(super) fn submit(width: u32, height: u32, rgba: &[u8]) {
    let mut guard = window();
    let Some(win) = guard.as_mut() else { return };
    let (w, h) = (width as i32, height as i32);
    if rgba.len() < (width * height * 4) as usize {
        return;
    }
    unsafe {
        if win.buffers != (w, h) {
            ANativeWindow_setBuffersGeometry(win.handle, w, h, RGBA_8888);
            win.buffers = (w, h);
        }
        let mut buffer = Buffer {
            width: 0,
            height: 0,
            stride: 0,
            format: 0,
            bits: std::ptr::null_mut(),
            reserved: [0; 6],
        };
        if ANativeWindow_lock(win.handle, &mut buffer, std::ptr::null_mut()) != 0 {
            return;
        }
        if buffer.format == RGBA_8888 && !buffer.bits.is_null() {
            let rows = h.min(buffer.height) as usize;
            let row = (w.min(buffer.width) * 4) as usize;
            for y in 0..rows {
                let from = &rgba[(h as usize - 1 - y) * width as usize * 4..][..row];
                let to = buffer.bits.add(y * buffer.stride as usize * 4);
                std::ptr::copy_nonoverlapping(from.as_ptr(), to, row);
            }
        }
        ANativeWindow_unlockAndPost(win.handle);
    }
}

fn set_surface(env: *mut c_void, surface: *mut c_void, width: i32, height: i32) {
    release_surface();
    let handle = unsafe { ANativeWindow_fromSurface(env, surface) };
    if handle.is_null() {
        return;
    }
    *window() = Some(Window {
        handle,
        size: (width.max(1), height.max(1)),
        buffers: (0, 0),
    });
}

fn release_surface() {
    if let Some(win) = window().take() {
        unsafe { ANativeWindow_release(win.handle) };
    }
}

/// `QuadNative.secondarySurface(Surface surface, int width, int height)`:
/// the presentation's surface exists, or changed size.
#[no_mangle]
pub extern "C" fn Java_quad_1native_QuadNative_secondarySurface(
    env: *mut c_void,
    _class: *mut c_void,
    surface: *mut c_void,
    width: i32,
    height: i32,
) {
    set_surface(env, surface, width, height);
}

/// `QuadNative.secondarySurfaceGone()`: the surface is about to be destroyed.
#[no_mangle]
pub extern "C" fn Java_quad_1native_QuadNative_secondarySurfaceGone(
    _env: *mut c_void,
    _class: *mut c_void,
) {
    release_surface();
}
