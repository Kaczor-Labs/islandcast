# Islandcast

A Dynamic Island for macOS that grows into a launcher, written in Rust with [gpui](https://gpui.rs). It shows a frosted pill at the top centre of an external display.

Status: experimental.

## Run

Needs macOS 14 or newer, Apple's Command Line Tools (`xcode-select --install`) and [rustup](https://rustup.rs). Xcode is not needed.

```sh
cargo run --release
```

The pill sits at the top centre of the first external display, its bottom edge on the menu bar's bottom edge, on every Space. The app has no Dock icon and does not take keyboard focus. With no external display connected the pill is hidden.

To quit, right-click the pill and choose Quit Islandcast, or run `pkill -x islandcast`.

## Map

- `crates/core`: pure logic with no OS calls, such as where the pill goes.
- `crates/mac`: everything that touches macOS, through objc2.
- `crates/ui`: the gpui views.
- `crates/app`: the `islandcast` binary, which wires the three together.
- `.github/workflows/ci.yml`: the checks.

## Develop

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`AGENTS.md` holds the rules for changes.
