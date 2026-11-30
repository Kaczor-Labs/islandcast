# Islandcast

A Dynamic Island for macOS that grows into a launcher, written in Rust with [GPUI Kit](https://github.com/longbridge/gpui-kit), which builds on [gpui](https://gpui.rs). It shows a frosted pill at the top centre of an external display.

Status: experimental.

## Run

Needs macOS 14 or newer, Apple's Command Line Tools (`xcode-select --install`) and [rustup](https://rustup.rs). Xcode is not needed.

```sh
cargo run --release
```

The pill sits at the top centre of the first external display, its bottom edge on the menu bar's bottom edge, on every Space. The app has no Dock icon and does not take keyboard focus. With no external display connected the pill is hidden.

To quit, right-click the pill and choose Quit Islandcast, or run `pkill -x islandcast`.

## Map

- `crates/core`: pure logic with no OS calls, one folder per feature (`island`: where the pill goes).
- `crates/ui`: the gpui views, one folder per feature.
- `crates/mac`: everything that touches macOS, through objc2.
- `crates/app`: the `islandcast` binary, which wires the three together.
- `crates/gallery`: the development-only `gallery` binary, which hosts reusable views with sample data.
- `docs/features`: one document per feature, with the rules that must not break.
- `docs/not-planned.md`: what this project has decided not to build.
- `.agents/skills`: guidance that coding agents load, with its sources and licences.
- `.github/workflows/ci.yml`: the checks.

## Develop

Run `cargo run -p gallery` to review the views. Press Space to open search, ↓ for Favorites and Suggestions, ⌘K for Actions and Esc to close. Try `se`, `v50`, `12*4.5` or `zzzz`. With search closed, press V for volume, B for brightness, D for a transfer and C for confirmation. Open Settings with `⌘,` and use F1 for System Actions or F2 for Display.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`AGENTS.md` holds the rules for changes.
