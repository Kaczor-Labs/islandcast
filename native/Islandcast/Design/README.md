# Native role tokens

The source generation is 2.1.1. To derive `tokens.json`, resolve the source's surface-1 and surface-2 references to their colour values, resolve the panel, keycap and base radii to points, and resolve the reveal duration and island grow/shrink timings to seconds. Project those values onto the island, launcher and Settings roles used here. Drop all other entries and all source names and metadata except the generation number. The SHA-256 in `tokens.sha256` pins the bytes of this audited subset. On top of that subset, issue #231 sets the owner's picks: a `#000000` island, the island outer, card and padding points, and 0.11 s / 0.09 s grow and shrink timings.

The Xcode build checks the pin, validates dark-mode WCAG AA contrast over `#000000`, compares `RoleTokens.swift` byte for byte and runs tiered `floor` / `reflex` gates for UI literals, accessibility, motion, focus and SwiftUI anti-slop patterns.

- `floor` gates (accessibility, reduceMotion, idle wake-ups, availability, focus) vs `reflex` gates (motion presets, anti-slop, Dynamic Type) determine severity and baseline eligibility (`design-role-token`, `wcag-contrast`, pin, and suppression errors are never baselined).
- Inline suppressions require a reason: `// disable-next-line <rule> -- <reason>` allows explicit audited exceptions on individual lines across both tiers.
- Known debt lives in `tokens-baseline.json` (regenerated when fixed; strict CI can pass `--no-baseline`).
- When the approved generation changes, derive and audit the new subset, update its pin and run `python3 check-tokens.py --write-mapping` from this folder. Run `python3 test-check-tokens.py` to exercise the linter.
