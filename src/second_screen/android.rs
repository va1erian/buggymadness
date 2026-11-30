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
use std::sync::atomic::{AtomicU32, Ordering};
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
    fn ANativeWindow_acquire(window: *mut c_void);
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

// The handle is only touched under the mutex, or through a reference of its own.
unsafe impl Send for Window {}

static WINDOW: Mutex<Option<Window>> = Mutex::new(None);
/// Bumped every time a window arrives, so the game can tell that the screen
/// it last drew on is not the one there now, and draw again.
static GENERATION: AtomicU32 = AtomicU32::new(0);

/// Which window the game last saw - see [`GENERATION`].
pub(super) fn generation() -> u32 {
    GENERATION.load(Ordering::Relaxed)
}

fn window() -> MutexGuard<'static, Option<Window>> {
    WINDOW.lock().unwrap_or_else(|e| e.into_inner())
}

/// The display's size in pixels, once its surface exists.
pub(super) fn size() -> Option<(i32, i32)> {
    window().as_ref().map(|w| w.size)
}

/// Copies `rgba` (top row first) onto the window.
///
/// Locking a window can wait for the display to take a buffer back, so it is
/// done on a reference of its own with the mutex let go: the UI thread must
/// always be able to swap or drop the window without waiting on a frame.
pub(super) fn submit(width: u32, height: u32, rgba: &[u8]) {
    let (w, h) = (width as i32, height as i32);
    if rgba.len() < (width * height * 4) as usize {
        return;
    }
    let (handle, resize) = {
        let mut guard = window();
        let Some(win) = guard.as_mut() else { return };
        unsafe { ANativeWindow_acquire(win.handle) };
        let resize = win.buffers != (w, h);
        win.buffers = (w, h);
        (win.handle, resize)
    };
    unsafe {
        if resize {
            ANativeWindow_setBuffersGeometry(handle, w, h, RGBA_8888);
        }
        let mut buffer = Buffer {
            width: 0,
            height: 0,
            stride: 0,
            format: 0,
            bits: std::ptr::null_mut(),
            reserved: [0; 6],
        };
        if ANativeWindow_lock(handle, &mut buffer, std::ptr::null_mut()) == 0 {
            let rows = h.min(buffer.height).max(0) as usize;
            let row = (w.min(buffer.width).max(0) * 4) as usize;
            let stride = buffer.stride.max(0) as usize * 4;
            if buffer.format == RGBA_8888 && !buffer.bits.is_null() && rows > 0 && row <= stride {
                // The last row needs no padding after it.
                let len = (rows - 1) * stride + row;
                let dst = std::slice::from_raw_parts_mut(buffer.bits, len);
                super::rows::copy_rows(rgba, width as usize * 4, dst, stride, rows, row);
            }
            ANativeWindow_unlockAndPost(handle);
        }
        ANativeWindow_release(handle);
    }
}

fn set_surface(env: *mut c_void, surface: *mut c_void, width: i32, height: i32) {
    let handle = unsafe { ANativeWindow_fromSurface(env, surface) };
    if handle.is_null() {
        release_surface(std::ptr::null_mut());
        return;
    }
    let old = window().replace(Window {
        handle,
        size: (width.max(1), height.max(1)),
        buffers: (0, 0),
    });
    GENERATION.fetch_add(1, Ordering::Relaxed);
    if let Some(old) = old {
        unsafe { ANativeWindow_release(old.handle) };
    }
}

/// Lets go of the window, if it is `handle` - or whatever window there is, for
/// a null `handle`. A late "destroyed" for a surface already replaced must not
/// take the new one down with it.
fn release_surface(handle: *mut c_void) {
    let mut guard = window();
    if guard
        .as_ref()
        .is_some_and(|w| handle.is_null() || w.handle == handle)
    {
        if let Some(win) = guard.take() {
            unsafe { ANativeWindow_release(win.handle) };
        }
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

/// `QuadNative.secondarySurfaceGone(Surface surface)`: that surface is about to
/// be destroyed.
#[no_mangle]
pub extern "C" fn Java_quad_1native_QuadNative_secondarySurfaceGone(
    env: *mut c_void,
    _class: *mut c_void,
    surface: *mut c_void,
) {
    // The same surface gives the same native window, so it names which one.
    let handle = unsafe { ANativeWindow_fromSurface(env, surface) };
    if !handle.is_null() {
        release_surface(handle);
        unsafe { ANativeWindow_release(handle) };
    }
}
