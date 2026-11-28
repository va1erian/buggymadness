#!/usr/bin/env bash
# Builds, signs and optionally installs the Android APK - no Gradle needed.
#
#   android/build.sh                # arm64 phones -> android/build/buggymadness.apk
#   ABIS="arm64-v8a x86_64" android/build.sh   # also the x86_64 emulator
#   android/build.sh install        # ...then adb install it
#   android/build.sh run            # ...install, launch, and follow its log
#
# Needs: rustup targets for each ABI, cargo-ndk, a JDK (javac, jar, keytool),
# and an Android SDK with build-tools, a platform and the NDK. The SDK is
# found from ANDROID_HOME (or ANDROID_SDK_ROOT); the newest NDK, build-tools
# and platform inside it are used unless ANDROID_NDK_HOME, BUILD_TOOLS or
# ANDROID_JAR say otherwise. Signs with the debug keystore, creating it if
# needed; set KEYSTORE, KEYSTORE_PASS and KEY_ALIAS to sign a release.
#
# Works from Git Bash on Windows as well as Linux and macOS.

set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
out="$here/build"
action="${1:-build}"

sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [[ -z "$sdk" || ! -d "$sdk" ]]; then
    echo "set ANDROID_HOME to the Android SDK" >&2
    exit 1
fi
# The newest entry in an SDK directory, or nothing if it is missing.
newest() { ls -d "$1"/* 2>/dev/null | sort -V | tail -n 1 || true; }
# Stops with a message when an SDK piece ($1) at $2 is missing.
need() {
    if [[ -z "$2" || ! -e "$2" ]]; then
        echo "no $1 found - install it with the SDK manager, or set $3" >&2
        exit 1
    fi
}
export ANDROID_HOME="$sdk"
ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$(newest "$sdk/ndk")}"
need NDK "$ANDROID_NDK_HOME" ANDROID_NDK_HOME
export ANDROID_NDK_HOME
build_tools="${BUILD_TOOLS:-$(newest "$sdk/build-tools")}"
need build-tools "$build_tools" BUILD_TOOLS
platform="$(newest "$sdk/platforms")"
android_jar="${ANDROID_JAR:-$platform/android.jar}"
need "platform android.jar" "$android_jar" ANDROID_JAR
abis="${ABIS:-arm64-v8a}"
min_sdk=26

# Windows ships the build tools as .exe and .bat.
tool() {
    for candidate in "$build_tools/$1" "$build_tools/$1.exe" "$build_tools/$1.bat"; do
        if [[ -f "$candidate" ]]; then
            echo "$candidate"
            return
        fi
    done
    echo "no $1 in $build_tools" >&2
    exit 1
}
aapt2="$(tool aapt2)"
d8="$(tool d8)"
zipalign="$(tool zipalign)"
apksigner="$(tool apksigner)"
adb="$sdk/platform-tools/adb"

echo "NDK          $ANDROID_NDK_HOME"
echo "build-tools  $build_tools"
echo "platform     $android_jar"
echo "ABIs         $abis"

rm -rf "$out"
mkdir -p "$out/apk" "$out/classes" "$out/dex"

# --- Native library ---------------------------------------------------------
targets=()
for abi in $abis; do
    targets+=(-t "$abi")
done
(cd "$here" && cargo ndk "${targets[@]}" -P "$min_sdk" -o "$out/apk/lib" build --release)

# --- Java glue --------------------------------------------------------------
javac -nowarn -Xlint:-options -source 11 -target 11 \
    -classpath "$android_jar" -d "$out/classes" "$here"/java/*.java
# One jar for d8, so paths with spaces in them survive.
(cd "$out/classes" && jar cf "$out/classes.jar" .)
"$d8" --release --min-api "$min_sdk" --lib "$android_jar" --output "$out/dex" \
    "$out/classes.jar"

# --- Package ----------------------------------------------------------------
"$aapt2" compile --dir "$here/res" -o "$out/res.zip"
"$aapt2" link -I "$android_jar" --manifest "$here/AndroidManifest.xml" \
    -R "$out/res.zip" --auto-add-overlay -o "$out/unaligned.apk"
cp "$out/dex/classes.dex" "$out/apk/"
(cd "$out/apk" && jar -u -M -f "$out/unaligned.apk" classes.dex lib)
"$zipalign" -p -f 4 "$out/unaligned.apk" "$out/aligned.apk"

# --- Sign -------------------------------------------------------------------
keystore="${KEYSTORE:-$HOME/.android/debug.keystore}"
pass="${KEYSTORE_PASS:-android}"
alias="${KEY_ALIAS:-androiddebugkey}"
if [[ ! -f "$keystore" ]]; then
    mkdir -p "$(dirname "$keystore")"
    keytool -genkeypair -keystore "$keystore" -storepass "$pass" -keypass "$pass" \
        -alias "$alias" -keyalg RSA -keysize 2048 -validity 10000 \
        -dname "CN=Android Debug,O=Android,C=US"
fi
"$apksigner" sign --ks "$keystore" --ks-pass "pass:$pass" --ks-key-alias "$alias" \
    --out "$out/buggymadness.apk" "$out/aligned.apk"
rm -f "$out/unaligned.apk" "$out/aligned.apk" "$out/buggymadness.apk.idsig"
echo "built $out/buggymadness.apk"

# --- Install and run --------------------------------------------------------
if [[ "$action" == install || "$action" == run ]]; then
    "$adb" install -r "$out/buggymadness.apk"
fi
if [[ "$action" == run ]]; then
    "$adb" logcat -c
    "$adb" shell am start -n com.buggymadness.game/.MainActivity
    "$adb" logcat -s SAPP:V RustStdoutStderr:V AndroidRuntime:E
fi
