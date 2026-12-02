# Islandcast

A Dynamic Island for macOS in Rust with GPUI Kit. Keep it lean: the smallest code that does the job.

## Product philosophy

- Make the pill on a notchless display comfortable to use first.
- Aim for zero idle wake-ups. React to events and keep polling out.
- Use stock GPUI Kit components and its default theme. Keep the interface simple and skip gimmicks.
- Base performance decisions on repeatable benchmarks of release builds.
- Keep public work AGPL-3.0-or-later compatible and private details out of every artifact.

## Layout

- The README's Map says what each crate holds. A feature is a module folder with the same name in `core` (its rules) and in `ui` (its view), and uses its own folder and the crate roots, never another feature's folder.
- Put a rule in `core` when it can be tested without a screen. `core` builds on Linux.
- Code in `core` that uses SQLite sits behind `#[cfg(feature = "storage")]`. `mac` builds `core` without that feature.
- Only `mac` calls macOS. Its public functions take and return plain Rust types, so no other crate imports objc2.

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

- Check the build with only Apple's Command Line Tools selected: `DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo build`.
- A worktree made for one task has its own `target`. Delete that `target` when the task's pull request is pushed and its checks have run locally.
- The app runs on the latest GPUI Kit, which brings gpui. An update repeats the idle measurement in `docs/features/island.md`.
- The minimum is macOS 14 (`.cargo/config.toml`): on older systems gpui wakes the app on every display refresh.
- The macOS job runs on our own Macs. A pull request from a fork gets a GitHub-hosted Mac, so outside code never runs on our machines; keep that condition.
- CI uses plain workflow steps. gpui's macOS backend builds only on a Mac, so `ui` and `app` are checked in the macOS job.
- Run what the README's Develop section lists before pushing.
- Where `cargo-gc` is installed, build through it so `target` stops growing: `cargo gc build`, `cargo gc clippy`, `cargo gc test --no-run`. Run the tests with plain `cargo test`: `cargo gc test` reads the test program's output as Cargo's log and can remove units still in use.

## Skills

Load the skill in `.agents/skills` that matches the work.

| Work                          | Skill                                                                |
| ----------------------------- | -------------------------------------------------------------------- |
| Any view, window or component | `gpui-kit`, plus `gpui-kit-design-guides` when the change is visible |
| Writing or changing Rust      | `rust-best-practices`                                                |
| Before opening a pull request | `rust-review` on your own diff; fix what it finds                    |

A hook refuses a Rust edit or `gh pr create` until the session has loaded the skill. Codex runs it only once it is trusted in that checkout (`/hooks`).

## Changing these rules

- Propose a rule under a "Suggested AGENTS.md additions" heading in the pull request description; leave this file alone during feature work.
- A rule gets a pull request of its own when it is non-obvious, came up more than once and is specific enough to act on. Write traps to avoid, not a description of the code.

## Public repository

- Write nothing that names a private machine, person, path, address or other project, in code, commits, pull requests or comments.
- The licence is AGPL-3.0-or-later (`LICENSE`, `NOTICE.md`, `license` in `Cargo.toml`). When you port from a new project, add it to `NOTICE.md` with its licence, as that file describes.
