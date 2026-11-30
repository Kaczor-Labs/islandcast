# Islandcast

A Dynamic Island for macOS in Rust with gpui. Keep it lean: the smallest code that does the job.

## Layout

- `core` holds pure logic and builds on Linux. Put a rule there when it can be tested without a screen.
- `mac` is the only crate that calls macOS (objc2). Its public functions take and return plain Rust types, so no other crate imports objc2.
- `ui` holds gpui views. `app` is the binary and only wires the others.
- Add a crate, trait, config layer or async runtime when real code needs it twice.

## The island must behave like a system element

- Idle CPU is 0.0%. React to events (`islandcast_mac::on_displays_changed`); add no timers or polling. After a change that could wake the app, measure a release build left alone for a minute: `top -l 61 -s 1 -pid <pid> -stats cpu,idlew`.
- gpui is pinned to an exact version in `Cargo.toml` because not every gpui version idles. Repeat the measurement before moving the pin.
- The minimum is macOS 14 (`.cargo/config.toml`): on older systems gpui wakes the app on every display refresh.
- Move the panel from a task of its own, never while gpui's app state is borrowed: gpui drops the scale update that a move to another display causes.
- The app never becomes active and its panel never takes the keyboard on a click. Keep the window a non-activating panel that becomes key only when it needs typing.
- The blur is the system's (`NSVisualEffectView` behind the window). Use public AppKit API only, and nothing that needs a privacy permission, such as screen capture.
- Geometry is in AppKit global coordinates: points, y grows upward, the primary display's bottom-left corner is the origin.
- A placement rule covers every display layout: none, one, several, built-in only. Test it in `core`.

## Build and checks

- The app builds with Apple's Command Line Tools alone. Keep gpui's `runtime_shaders` feature, and check with `DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo build`.
- CI uses GitHub-hosted runners and plain workflow steps. Linux tests `core` and type-checks `mac` and `ui` for the macOS target, each with only its own dependency features. gpui's macOS backend builds only on a Mac, so `app` is linted and built in the macOS job.
- Run what the README's Develop section lists before pushing.

## Public repository

- Write nothing that names a private machine, person, path, address or other project, in code, commits, pull requests or comments.
- The licence is not chosen yet. Add no licence file.
