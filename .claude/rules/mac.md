---
paths:
  - "crates/mac/**"
---

- Keep macOS calls and `objc2` in this crate. Use plain Rust types in public interfaces.
- Keep the `islandcast-core` dependency free of the `storage` feature so Linux can type-check the macOS target without building SQLite for it.
- Build on macOS with `DEVELOPER_DIR=/Library/Developer/CommandLineTools`.
