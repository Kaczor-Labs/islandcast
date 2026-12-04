# Agent skills

Guidance that coding agents load while working on this repository. `.claude/skills` links here, so every agent reads the same files.

`ui-verification` (including `motion.md`) is written for this repository and carries its licence, AGPL-3.0-or-later. It verifies a change to the native app with a build, the end-to-end tests, 2x offscreen captures and a Reproducible Critic Ledger pass.

The folders in the table are copies of other projects' work and keep those projects' licences. To refresh one, copy the same paths from a newer commit and update its row.

| Folder                   | Source                                                                                              | Version           | Licence    | Changes                                                                                                    |
| ------------------------ | --------------------------------------------------------------------------------------------------- | ----------------- | ---------- | ---------------------------------------------------------------------------------------------------------- |
| `rust-best-practices`    | [BeautifulRust](https://github.com/morganlinton/BeautifulRust), `skills/rust-best-practices`        | commit `b971843`  | MIT        | Evals left out.                                                                                            |
| `rust-review`            | [BeautifulRust](https://github.com/morganlinton/BeautifulRust), `skills/rust-review`                | commit `b971843`  | MIT        | Evals left out. Added GPUI idle and macOS FFI checks.                                                      |
| `gpui-kit`               | [GPUI Kit](https://github.com/longbridge/gpui-kit), `skills/gpui-kit`                               | tag `v0.12.0`     | Apache-2.0 | Legacy-only (retire in cutover PR). The two licence files come from its root.                              |
| `gpui-kit-design-guides` | [GPUI Kit](https://github.com/longbridge/gpui-kit), `skills/gpui-kit-design-guides`                 | tag `v0.12.0`     | Apache-2.0 | Legacy-only (retire in cutover PR). The two licence files come from its root.                              |
| `macos-notch-ui`         | [macOS App Skills](https://github.com/fayazara/macos-app-skills), `notch-ui`                        | commit `a60365a`  | MIT        | Adapted for Islandcast: aligned placement with `docs/features/island.md` and `pill_frame_with`, replaced timed delays and literal springs with interruptible tokenized transitions, and updated the description. The source states MIT in its README only. |

The two GPUI Kit folders follow the `gpui-kit` version in `Cargo.lock`: after an update of the crate, copy them again from the tag of that version.

The guides in `gpui-kit/references/coding-guides.md` and `gpui-kit-design-guides/references/design-guides.md` are unchanged copies of GPUI Kit's documentation, whose prose is also offered under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/): GPUI Kit, [Coding Guides](https://gpui-kit.com/docs/coding-guides) and [Design Guides](https://gpui-kit.com/docs/design-guides). `LICENSE-DOCS.md` in each folder has the terms.
