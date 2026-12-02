---
paths:
  - "crates/app/**"
---

- Wire `core`, `mac` and `ui` in the binary. Route native calls through `mac` and keep `objc2` out of this crate.
- Enable `islandcast-core/storage` here. Keep the shared dependency's default features off.
- Build on macOS with `DEVELOPER_DIR=/Library/Developer/CommandLineTools`.
