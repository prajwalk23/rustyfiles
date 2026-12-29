@AGENTS.md

# Claude Code notes

This file adds to AGENTS.md (imported above), which holds the rules. Keep changes to this file out of pull requests to
`gelenmedya/rustyfiles` unless the pull request is about it.

## Toolchain and commands

Rust **1.100 or newer** is required (`rust-version` in the root `Cargo.toml`); run `rustup update stable` if cargo refuses
to build. Windows also needs the Visual Studio Build Tools ("Desktop development with C++").

```
cargo run --release -p rf-app --bin rustyfiles          # run it
cargo build --profile fast -p rf-app                    # optimised build without LTO: target/fast/rustyfiles.exe
cargo test -p rf-core <part_of_test_name>               # one test
cargo test -p rf-archive --test <file_in_tests_folder>  # one integration test file
cargo test --workspace                                  # what CI runs
cargo deny check advisories licenses sources bans       # needs cargo-deny; no GPL or AGPL dependencies (deny.toml)
python scripts/i18n_check.py                            # locale files against _source.json
```

In a fork with an `upstream` remote for `gelenmedya/rustyfiles`, `git fetch upstream main` does the fetch that AGENTS.md
asks for.

CI (on pull requests and by hand, not on pushes to `main`) runs more than AGENTS.md lists: `cargo check` and `cargo test`
of `rf-linux` on Linux, `cargo-deny`, an ARM64 release build that includes `rf-shellguard`, `rf-elevate` and
`rf-launcher`, and a Linux `cargo check -p rf-app` that does not fail the run.

## Architecture

**One program, many modes.** `crates/rf-app/src/main.rs` only calls `rf_app::main()` in `lib.rs`, which looks at the first
argument before starting the normal window: DirectLook (`--directlook`, code in `look/`), the Dock and shell host
(`--dock`, `--shell`, code in `dock/` and `shell/`), and short-lived helper processes (elevated delete, right-click menu
extensions, IME settings).

**The platform layer is swapped by name.** On Linux, `lib.rs` says `extern crate rf_linux as rf_win;`, and
`linux_stubs.rs` stands in for Windows-only modules of `rf-app`. A new or changed `rf_win::` call in shared code needs a
counterpart in `rf-linux`, or `#[cfg(windows)]`. A Windows-only build does not show the break.

**Crates that AGENTS.md does not describe:**

| Crate | What it is |
| --- | --- |
| `rf-ui` | widgets, theme and layout on GPUI |
| `rf-glass` | HyperGlass, the live frosted window background |
| `rf-player` | media player of the preview (audio, video) |
| `rustdecoder` | video engine: parsing in Rust, decoding on the GPU |
| `rf-jxl` | JPEG XL encoder for the thumbnail cache |
| `rf-startup` | what Windows starts at sign-in, without Windows API calls |
| `rf-elevate` | helper for jobs that need administrator rights |
| `rf-linux` | Linux platform layer (see above) |

**Separate workspaces:** `macos/` with `crates/rf-mac`, and `fuzz/` (nightly).

**Patched dependencies** (`[patch.crates-io]`, root `Cargo.toml`): GPUI is the project's fork `gelenmedya/rf-gpui`, and
all its crates are pinned to the same `rev`. `vendor/velopack` and `vendor/symphonia-codec-aac` carry local fixes; see
their `VENDORED.md`.

**Build settings that change behaviour:** release builds use `panic = "abort"`, so a panic ends the program and
`catch_unwind` cannot save it. `.cargo/config.toml` links the C runtime statically on Windows.

## Finding your way

`crates/rf-app/src` and `crates/rf-win/src` each hold well over a hundred files, and some files are thousands of lines.
Search by name before reading. A local code graph is kept in `.code-review-graph/` (ignored by git); refresh it with
`code-review-graph update`.
