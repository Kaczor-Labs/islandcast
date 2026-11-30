---
name: gpui
description: gpui reference for entities, contexts, elements, layout and style, actions, focus, events, async work, globals and tests. Use when writing or reviewing code that imports gpui.
---

# gpui

This repository imports `gpui` directly, at the version pinned in `Cargo.toml`. The references were written for GPUI Kit, which re-exports gpui as `gpui_kit`, so read `gpui::` wherever they write `gpui_kit::`. `gpui_kit::component` (`h_flex`, `v_flex`, the ready-made components) is a crate this repository does not depend on: build those from `div()`.

The pinned gpui source in Cargo's registry is the authority. When a reference and the compiler disagree, read that source.

| Task                               | Reference                                         |
| ---------------------------------- | ------------------------------------------------- |
| State in `Entity<T>`, `WeakEntity` | [entity.md](references/entity.md)                 |
| `App`, `Window`, `Context<T>`      | [context.md](references/context.md)               |
| `div()`, flexbox, sizing, overflow | [layout-style.md](references/layout-style.md)     |
| `ElementId`, `.id()`, keyed state  | [element-id.md](references/element-id.md)         |
| A custom `Element`                 | [element.md](references/element.md)               |
| `actions!`, key bindings           | [action.md](references/action.md)                 |
| `FocusHandle`, keyboard navigation | [focus-handle.md](references/focus-handle.md)     |
| `cx.emit`, `subscribe`, `observe`  | [event.md](references/event.md)                   |
| `cx.spawn`, `Task`, background I/O | [async.md](references/async.md)                   |
| `Global`, app-wide state           | [global.md](references/global.md)                 |
| `#[gpui::test]`, `TestAppContext`  | [test.md](references/test.md)                     |

`entity.md`, `element.md` and `test.md` each link to their deeper files (`-api`, `-patterns`, `-examples`, `-best-practices`, `-advanced`, `-reference`).
