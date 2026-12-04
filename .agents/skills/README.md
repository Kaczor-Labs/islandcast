# Agent skills

Guidance that coding agents load while working on this repository. `.claude/skills` links here, so every agent reads the same files.

`ui-verification` (including `motion.md`) is written for this repository and carries its licence, AGPL-3.0-or-later. It verifies a change to the native app with a build, the end-to-end tests, 2x offscreen captures and a Reproducible Critic Ledger pass.

The folders in the table are copies of other projects' work and keep those projects' licences. To refresh one, copy the same paths from a newer commit and update its row.

| Folder                   | Source                                                                                              | Version           | Licence    | Changes                                                                                                    |
| ------------------------ | --------------------------------------------------------------------------------------------------- | ----------------- | ---------- | ---------------------------------------------------------------------------------------------------------- |
| `rust-best-practices`    | [BeautifulRust](https://github.com/morganlinton/BeautifulRust), `skills/rust-best-practices`        | commit `b971843`  | MIT        | Evals left out.                                                                                            |
| `rust-review`            | [BeautifulRust](https://github.com/morganlinton/BeautifulRust), `skills/rust-review`                | commit `b971843`  | MIT        | Evals left out. Added idle wake-up and macOS FFI checks.                                                   |
| `macos-notch-ui`         | [macOS App Skills](https://github.com/fayazara/macos-app-skills), `notch-ui`                        | commit `a60365a`  | MIT        | Adapted for Islandcast: aligned placement with `docs/features/island.md` and `pill_frame_with`, replaced timed delays and literal springs with interruptible tokenized transitions, and updated the description. The source states MIT in its README only. |

