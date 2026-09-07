#!/usr/bin/env bash
# Captures the same fixed set of world-space screenshots from two git refs,
# so a visual change (or the absence of one) can be checked by looking at
# paired images instead of by memory or by re-litigating a chat argument.
#
# Usage:
#   scripts/visual-compare.sh <before-ref> [after-ref] [seed]
#
#   before-ref   Any git ref (commit, branch, tag) - the "old" state.
#   after-ref    Any git ref. Defaults to HEAD (the current branch tip).
#   seed         World seed both refs are captured with. Defaults to 1000,
#                the project's own convention for a fixed benchmark seed
#                (see bench::run and the graphics-perf-benchmark skill).
#
# Output: screenshots/compare/before/*.png and screenshots/compare/after/*.png
# (or whatever labels you pass - see --label below), one file per named
# viewpoint in tools/visual_compare_snippet.rs, same filenames on both
# sides so an image diff tool or just eyeballing pairs works directly.
#
# How it works: each ref is checked out into its own throwaway git worktree,
# a small, deliberately API-minimal capture harness (tools/visual_compare_*)
# is spliced into that worktree's copy of src/main.rs - not that ref's own
# tooling, which may not exist yet on an old ref - built in release mode,
# and run with the harness's own env-var trigger. The worktree is removed
# afterwards either way.
#
# Requires: cargo, and enough of a display for macroquad to open a window
# (same requirement as --render-bench/--biome-tour - see that skill).
set -euo pipefail

BEFORE_REF="${1:?usage: scripts/visual-compare.sh <before-ref> [after-ref] [seed]}"
AFTER_REF="${2:-HEAD}"
SEED="${3:-1000}"

REPO_ROOT="$(git rev-parse --show-toplevel)"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SNIPPET_FN="$SCRIPT_DIR/../tools/visual_compare_snippet.rs"
SNIPPET_HOOK="$SCRIPT_DIR/../tools/visual_compare_main_hook.rs"
WORK_BASE="${TMPDIR:-/tmp}/visual-compare-$$"

[ -f "$SNIPPET_FN" ] || { echo "missing $SNIPPET_FN" >&2; exit 1; }
[ -f "$SNIPPET_HOOK" ] || { echo "missing $SNIPPET_HOOK" >&2; exit 1; }

# Splices the capture harness into one worktree's src/main.rs:
# - the function + const table go right before `fn window_conf() -> Conf {`
# - the env-var trigger goes right after `async fn main() {`
# Both anchors are exact, unchanged text going back to well before this
# tool existed (checked against the pre-overhaul commit directly) - if a
# future refactor renames window_conf or the main() signature, update the
# anchors below.
splice_harness() {
    local main_rs="$1"
    local fn_line hook_line tmp

    fn_line="$(grep -n '^fn window_conf() -> Conf {$' "$main_rs" | head -1 | cut -d: -f1)"
    if [ -z "$fn_line" ]; then
        echo "could not find 'fn window_conf() -> Conf {' anchor in $main_rs" >&2
        return 1
    fi
    tmp="$(mktemp)"
    head -n $((fn_line - 1)) "$main_rs" > "$tmp"
    cat "$SNIPPET_FN" >> "$tmp"
    echo >> "$tmp"
    tail -n +"$fn_line" "$main_rs" >> "$tmp"
    mv "$tmp" "$main_rs"

    hook_line="$(grep -n '^async fn main() {$' "$main_rs" | head -1 | cut -d: -f1)"
    if [ -z "$hook_line" ]; then
        echo "could not find 'async fn main() {' anchor in $main_rs" >&2
        return 1
    fi
    tmp="$(mktemp)"
    head -n "$hook_line" "$main_rs" > "$tmp"
    cat "$SNIPPET_HOOK" >> "$tmp"
    tail -n +$((hook_line + 1)) "$main_rs" >> "$tmp"
    mv "$tmp" "$main_rs"
}

# Builds and runs the harness for one ref, writing into
# screenshots/compare/<label>/ under the *repo root* (not the worktree),
# so both sides land somewhere you'd actually look, and survive the
# worktree being removed afterwards.
capture_one() {
    local ref="$1" label="$2"
    local wt="$WORK_BASE/$label"

    echo "== $label ($ref) =="
    git worktree add --detach "$wt" "$ref" >/dev/null
    trap "git worktree remove --force '$wt' >/dev/null 2>&1 || true" RETURN

    splice_harness "$wt/src/main.rs"

    ( cd "$wt" && cargo build --release --quiet )

    mkdir -p "$REPO_ROOT/screenshots/compare/$label"
    rm -f "$REPO_ROOT/screenshots/compare/$label"/*.png 2>/dev/null || true

    (
        cd "$REPO_ROOT"
        VISUAL_COMPARE_SEED="$SEED" VISUAL_COMPARE_LABEL="$label" \
            "$wt/target/release/buggymadness.exe"
    )

    git worktree remove --force "$wt" >/dev/null 2>&1 || true
    trap - RETURN
}

mkdir -p "$WORK_BASE"
capture_one "$BEFORE_REF" "before"
capture_one "$AFTER_REF" "after"
rmdir "$WORK_BASE" 2>/dev/null || true

echo
echo "Done. Compare screenshots/compare/before/<name>.png against"
echo "screenshots/compare/after/<name>.png for each of:"
grep -o '("[a-z_]*"' "$SNIPPET_FN" | tr -d '("' | sed 's/^/  - /'
