# Islandcast

A Dynamic Island for macOS: a Rust core under a native SwiftUI and AppKit app built with Xcode. Keep it lean: the smallest code that does the job.

## Product philosophy

- Make the pill on a notchless display comfortable to use first.
- Aim for zero idle wake-ups. React to events and keep polling out.
- Use stock SwiftUI and AppKit controls. Keep the interface simple and skip gimmicks.
- Base performance decisions on repeatable benchmarks of release builds.
- Keep public work AGPL-3.0-or-later compatible and private details out of every artifact.

## Layout

- The README's Map says what each crate holds. A feature is a module folder with the same name in `core` (its rules) and where its view lives (`ui`, then the native app), and uses its own folder and the crate roots, never another feature's folder.
- Put a rule in `core` when it can be tested without a screen. `core` builds on Linux.
- Code in `core` that uses SQLite sits behind `#[cfg(feature = "storage")]`. `mac` builds `core` without that feature.
- In Rust, only `mac` calls macOS. Its public functions take and return plain Rust types, so no other crate imports objc2.
- In Rust, only `linux` and `linux-ui` call Linux. Only `linux-ui` links C libraries (GTK4, `gtk4-layer-shell`, behind `--features gtk`); `linux` event sources expose descriptors and start no thread or timer.
- No crate in the workspace links `libwayland-client` directly or enables `wayland-backend/client_system`, `wayland-sys/client` or `gdk4-wayland/wayland_crate`; `crates/linux-ui/tests/check-linkage.sh` enforces it.
- The Linux interface reads `design/gtk/obsidian-gtk.css` and `crates/linux-ui/src/style_tokens.rs`, both written by `design/gtk/generate-gtk-css.py`; never edit them by hand.

## Native app

- The interface is a native Xcode app in SwiftUI and AppKit.
- The app is dark. Its surfaces use the system's native glass on macOS 26 and newer and are solid on older systems, down to macOS 14.
- The native app holds views and windows only.
- Swift reaches Rust only through the C ABI of one static library, `libislandcast_core.a`. Keep that ABI thin and versioned: plain C types cross it, and a change to it raises its version.
- Heavy work runs in a worker: a short-lived process the app starts itself for one job. The worker exits when the job ends, so only the interface process runs between jobs.
- Each C ABI function has a Rust test that calls it through the ABI. Swift code comes with tests that `xcodebuild test` runs in the macOS job.

## Interface

- The launcher and Settings follow Tinycast's look and behaviour. The one difference: the launcher grows out of the island pill.

## Porting

- Features are ported to Rust from the projects in `NOTICE.md`, with the same logic and behaviour as the source. Port the source's tests with the code.
- Leave out what the source hides from its user: a view or control the source replaces with nothing, and everything only that view reaches. List it under "Left out" in the pull request.
- A port reaches macOS the way its source does, including system functions the source loads at run time with `dlopen` and `dlsym`. Keep every capability the source has; a pull request lists what it leaves out and why.
- A ported file starts with a comment naming the source project, the source file, its commit and its licence. A project missing from `NOTICE.md` needs the owner's word before anything is ported from it.
- Port only from sources whose licence allows use under AGPL-3.0: AGPL-3.0, GPL-3.0, MIT, BSD, Apache-2.0.

## Features and proposals

- Each feature has a document in `docs/features/` with the invariants that must hold. Read it before changing the feature.
- A pull request that adds or changes a feature updates that feature's document in the same pull request.
- Read `docs/not-planned.md` before proposing something new.
- A pull request that changes anything visible stays open until the owner has seen it running and approved it.

## Build and checks

- Xcode builds the native app. Cargo builds the Rust crates and `libislandcast_core.a`, and needs no Xcode.
- A worktree made for one task has its own `target`. Delete that `target` when the task's pull request is pushed and its checks have run locally.
- The minimum is macOS 14: `.cargo/config.toml` and the native app's deployment target name the same version.
- The macOS job runs on our own Macs. A pull request from a fork gets a GitHub-hosted Mac, so outside code never runs on our machines; keep that condition.
- CI uses plain workflow steps. The macOS jobs check what only a Mac builds: the macOS adapter and the native app. Three exceptions, each pinned to a commit SHA: the hosted Linux jobs cache Cargo, saved only on a push and restored read-only in a pull request so a pull request never writes the cache, a pull request that changes `native/` uploads its UI snapshots as an artifact for review, and a pull request that changes `crates/linux-ui/` or `design/gtk/` uploads its Linux UI snapshots as an artifact for review.
- Run what the README's Develop section lists before pushing.
- Where `cargo-gc` is installed, build through it so `target` stops growing: `cargo gc build`, `cargo gc clippy`, `cargo gc test --no-run`. Run the tests with plain `cargo test`: `cargo gc test` reads the test program's output as Cargo's log and can remove units still in use.

## Skills

Load the skill in `.agents/skills` that matches the work.

| Work                                                   | Skill                                                                                   |
| ------------------------------------------------------ | --------------------------------------------------------------------------------------- |
| Editing Swift under `native/` or verifying native UI   | `ui-verification`                                                                       |
| The island pill or panel geometry in the native app    | `macos-notch-ui`                                                                        |
| Writing or changing Rust, the C ABI included           | `rust-best-practices` (optional reference; not enforced by the hook)                    |
| Before opening a pull request                          | `rust-review` on your own diff; fix what it finds                                       |

A hook refuses a Swift edit under `native/` or `gh pr create` until the session has loaded the skill. Codex runs it only once it is trusted in that checkout (`/hooks`).

## Changing these rules

- Propose a rule under a "Suggested AGENTS.md additions" heading in the pull request description; leave this file alone during feature work.
- A rule gets a pull request of its own when it is non-obvious, came up more than once and is specific enough to act on. Write traps to avoid, not a description of the code.

## Public repository

- Write nothing that names a private machine, person, path, address or other project, in code, commits, pull requests or comments.
- The licence is AGPL-3.0-or-later (`LICENSE`, `NOTICE.md`, `license` in `Cargo.toml`). When you port from a new project, add it to `NOTICE.md` with its licence, as that file describes.
