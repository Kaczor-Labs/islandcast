# Islandcast

A Dynamic Island for macOS in Rust with gpui. Keep it lean: the smallest code that does the job.

## Layout

- A feature is a module folder with the same name in `core` (its rules) and in `ui` (its view): `island` today. A feature uses its own folder and the crate roots, never another feature's folder.
- `core` holds pure logic and builds on Linux. Put a rule there when it can be tested without a screen.
- `mac` is the only crate that calls macOS (objc2), organised by capability, such as the panel and the display list. Its public functions take and return plain Rust types, so no other crate imports objc2.
- `ui` holds gpui views. `app` is the binary and only wires the others.

## Features and proposals

- Each feature has a document in `docs/features/` with the invariants that must hold. Read it before changing the feature.
- A pull request that adds or changes a feature updates that feature's document in the same pull request.
- Read `docs/not-planned.md` before proposing something new.
- A pull request that changes anything visible stays open until the owner has seen it running and approved it.

## Build and checks

- Check the build with only Apple's Command Line Tools selected: `DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo build`. gpui's `runtime_shaders` feature is what makes that work; keep it.
- gpui is pinned to an exact version in `Cargo.toml` because not every gpui version idles. Repeat the idle measurement in `docs/features/island.md` before moving the pin.
- The minimum is macOS 14 (`.cargo/config.toml`): on older systems gpui wakes the app on every display refresh.
- The Linux job runs on GitHub's runners and the macOS job on our own Macs. A pull request from a fork gets a GitHub-hosted Mac, so outside code never runs on our machines; keep that condition.
- CI uses plain workflow steps. Linux tests `core` and type-checks `mac` and `ui` for the macOS target, each with only its own dependency features. gpui's macOS backend builds only on a Mac, so `app` is linted and built in the macOS job.
- Run what the README's Develop section lists before pushing.

## Public repository

- Write nothing that names a private machine, person, path, address or other project, in code, commits, pull requests or comments.
- The repository has no licence by the owner's decision. All rights are reserved. Add no licence file.
