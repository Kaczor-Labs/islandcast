---
paths:
  - "crates/ui/**"
---

- Use stock GPUI Kit components (`gpui-component`) and the default theme. Read `gpui-kit-design-guides` for visible changes.
- Match each feature folder to its `core` folder. Use the crate roots to connect features and keep direct imports out of other feature folders.
- Run checks that build GPUI's macOS backend on a Mac.
