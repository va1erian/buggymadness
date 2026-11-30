# Buggy Madness on Android

The game's own sources, built as the native library of a small Android app.
No Gradle: `build.sh` compiles the Rust with `cargo-ndk`, the Java glue with
`javac` and `d8`, packs it with `aapt2`, and signs it with `apksigner`.

## What is here

| File | Holds |
| --- | --- |
| `Cargo.toml` | A `cdylib` package over `../src/main.rs`, so desktop builds and CI never see it |
| `java/MainActivity.java` | miniquad's stock activity, plus the gamepad bridge, keep-screen-on and immersive fullscreen |
| `java/QuadNative.java` | The native methods - miniquad's, and the game's `padButton` / `padAxes` / `padConnected` / `secondarySurface` |
| `java/SkyScreen.java` | A `Presentation` on a second display, for the course map |
| `AndroidManifest.xml` | Landscape, GLES 2, touchscreen and gamepad both optional |
| `res/drawable/icon.xml` | The launcher icon, as a vector |
| `build.sh` | Builds, signs, and optionally installs and runs the APK |

The Rust side of the gamepad bridge is `src/input/android.rs`, which fills
the same `PadInput` values gilrs does on desktop - gilrs has no Android
backend - so rebinding, the options screen and the prompts work unchanged.
Touch input is `src/input/touch.rs` (the driving pad and tap detection) and
`src/game/touch.rs` (each screen's buttons, which stand in for its keys).

## Second screen

On a handheld with two displays (Retroid Pocket Duo) the game stays on the
display the app launched on, and `SkyScreen` puts a `Presentation` on the other
one. The game paints a flat course map of the whole circuit once per race on
the CPU (`src/second_screen/`), lays the car markers over it, and copies it
onto that presentation's surface through an `ANativeWindow` when a marker has
moved (at most 20 times a second). No GL work or readback. Without a second display none of this runs. If the two screens come out the
wrong way round, launch the app on the other one:
`adb shell am start --display <id> -n com.buggymadness.game/.MainActivity`.

On desktop, `SKY_PREVIEW=1` insets the same map in the corner of the window.

## Building

You need the Rust targets, `cargo-ndk`, a JDK, and an Android SDK with an NDK,
build-tools and a platform:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk
export ANDROID_HOME=/path/to/android/sdk      # e.g. /e/androidsdk2 in Git Bash
android/build.sh                              # -> android/build/buggymadness.apk
```

`ABIS="arm64-v8a x86_64"` adds the emulator's ABI (the default is arm64 only).
`android/build.sh install` installs it over `adb`; `android/build.sh run`
installs, launches, and follows its log. A panic is printed to logcat under the
`SAPP` tag.

The APK is signed with the debug keystore (`~/.android/debug.keystore`, made if
missing). For a release, set `KEYSTORE`, `KEYSTORE_PASS` and `KEY_ALIAS`.

## Platform notes

- Records, tuning and bindings are saved in the app's private files directory - an app's
  working directory is `/`, which it cannot write.
- The HUD font is the system's Roboto, read straight from `/system/fonts`.
- miniquad asks EGL for exactly `sample_count` samples, and Android offers 0 or
  4, so the game asks for 0 there (`window_conf` in `src/main.rs`).
- Android's Back key or gesture works as Escape: it pauses a race and backs
  out of menus.
- Rumble is desktop-only for now: Android pads vibrate through a system
  service the activity does not expose.
