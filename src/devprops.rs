//! Run-time switches for profiling on Android, where there is no environment to set.
//!
//! `adb shell setprop debug.bm.<name> <value>` sets one; the game reads it at
//! start-up. Used for `seed`, `demo`, `perf`, `sync` and `tier` - see
//! `docs/duo-profiling.md`. Everywhere else there are none.

/// Whether `debug.bm.<name>` is set to anything but empty or `0`.
pub fn flag(name: &str) -> bool {
    get(name).is_some_and(|v| v != "0")
}

/// The value of `debug.bm.<name>`, if it is set and not empty.
pub fn get(name: &str) -> Option<String> {
    #[cfg(target_os = "android")]
    {
        use std::ffi::{c_char, c_int, CString};
        extern "C" {
            fn __system_property_get(name: *const c_char, value: *mut c_char) -> c_int;
        }
        let key = CString::new(format!("debug.bm.{name}")).ok()?;
        // PROP_VALUE_MAX is 92, including the terminator.
        let mut value = [0 as c_char; 92];
        let len = unsafe { __system_property_get(key.as_ptr(), value.as_mut_ptr()) };
        if len <= 0 {
            return None;
        }
        let bytes: Vec<u8> = value[..len as usize].iter().map(|&c| c as u8).collect();
        String::from_utf8(bytes).ok().filter(|v| !v.is_empty())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = name;
        None
    }
}
