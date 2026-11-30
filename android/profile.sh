#!/usr/bin/env bash
# Builds a profiling APK (fixed seed, PERF_LOG on), installs it on the attached
# Retroid Pocket Duo, starts a race, then saves a screenshot of each display and
# the profiler's lines. See docs/duo-profiling.md. Run from Git Bash:
#   ANDROID_HOME=/e/androidsdk2 android/profile.sh [seed] [outdir]
# Afterwards reinstall a clean APK: ANDROID_HOME=... android/build.sh install
set -euo pipefail
cd "$(dirname "$0")/.."
SEED=${1:-1000}
OUT=${2:-android/build/profile}
ADB="${ANDROID_HOME:?set ANDROID_HOME}/platform-tools/adb.exe"
PKG=com.buggymadness.game
mkdir -p "$OUT"

# build.sh must NOT run with MSYS_NO_PATHCONV; adb needs it (it mangles /sdcard-style paths).
BM_SEED=$SEED PERF_LOG=1 android/build.sh install
export MSYS_NO_PATHCONV=1

# Physical display ids for `screencap -d`: first is the main (1920x1080) screen,
# second the 1280x960 one the Presentation uses.
mapfile -t IDS < <("$ADB" shell dumpsys SurfaceFlinger --display-id | grep -o 'Display [0-9]*' | cut -d' ' -f2)
MAIN=${IDS[0]}; SECOND=${IDS[1]}

"$ADB" shell am force-stop $PKG
"$ADB" logcat -c
"$ADB" shell am start -n $PKG/.MainActivity >/dev/null
sleep 15
"$ADB" shell input tap 1305 815      # PREVIEW on the 1920x1080 title screen
sleep 25                             # world generation, then the fly-over
"$ADB" exec-out screencap -p -d "$MAIN"   > "$OUT/main.png"
"$ADB" exec-out screencap -p -d "$SECOND" > "$OUT/second.png"
"$ADB" logcat -d -s SAPP | grep 'perf:' > "$OUT/perf.log" || true
echo "saved $OUT/main.png $OUT/second.png $OUT/perf.log"
grep -E 'fps, worst' "$OUT/perf.log" | tail -3 | cut -c1-400
