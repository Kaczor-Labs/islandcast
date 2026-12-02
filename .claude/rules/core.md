---
paths:
  - "crates/core/**"
---

- Keep feature logic testable on Linux without a screen or OS calls.
- Gate SQLite code with `#[cfg(feature = "storage")]` so consumers can build without SQLite.
- Keep feature modules independent. Use the crate root for shared code.
