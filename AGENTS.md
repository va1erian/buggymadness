# Working on buggymadness

Rules for anyone - person or agent - changing this repository.

## Keep files under 500 lines

No source file may exceed 500 lines, tests included (`wc -l`).

- When a change would push a file past 500, split it first: turn `foo.rs`
  into `foo/mod.rs` plus submodules grouped by responsibility (use `git mv`
  so history follows), and move tests into child modules (`foo/tests.rs`, or
  `foo/tests/*.rs` when they need several files).
- Splitting is a pure move: no behaviour changes, no renames. Keep every
  path other code uses working by re-exporting from `mod.rs`, and widen
  visibility only as far as needed (`pub(super)` before `pub(crate)`).
- Every new file starts with a one-line `//!` doc saying what it holds.

## The build must be clean

Before every commit, all of these must pass with no warnings, from the
repository root - the same checks CI runs (`.github/workflows/ci.yml`):

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --release --all-features
cargo build --release
```

- No compiler warnings and no clippy findings, in tests as much as in the
  game. Fix the cause; do not silence a lint with `#[allow(...)]` unless the
  code is genuinely right and a comment says why.
- Shaders compile only at run time. After touching `src/shaders/` or
  `src/gfx/`, run `--render-bench --seed 1000` and check its output has no
  `failed to compile` lines.
- A change to rendering, streaming or scenery gets a before/after number:
  see `docs/performance.md` and `PERF_LOG=1`.
