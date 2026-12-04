---
name: ui-verification
description: Verify a native app change under `native/` with an Xcode build, end-to-end tests, 2x offscreen captures, and a Reproducible Critic Ledger pass. Use when editing SwiftUI or AppKit code in `native/` or reviewing visible native UI changes before reporting them ready. Does not cover Rust core-only changes.
---

# UI verification

Read [motion.md](motion.md) whenever a change touches animation, panel transitions, glass surfaces, or Reduce Motion.

Four steps, in order. Each ends on a criterion; the change is verified when all four hold. Builds and captures go to a scratch folder outside the checkout:

```sh
scratch=$(mktemp -d)
native() {
  xcodebuild -project native/Islandcast.xcodeproj -scheme Islandcast \
    -destination "platform=macOS,arch=$(uname -m)" ONLY_ACTIVE_ARCH=YES \
    -derivedDataPath "$scratch/build" "$@"
}
```

## 1. Build

```sh
native build
python3 native/check-bundle.py "$scratch/build/Build/Products/Debug/Islandcast.app"
```

Done when both exit 0. The tests and captures below need no running app. Launching the built app is for the owner's look at a visible change, on a Mac where that is allowed.

## 2. End-to-end tests

```sh
native test
```

Done when it prints `** TEST SUCCEEDED **`. The tests mount the real panel and the Settings window on temporary storage through `LiveIsland` in `native/Tests/LiveIsland.swift`. A change to how a person opens, types into, moves through or closes a surface adds a test to `native/Tests/InteractionTests.swift` that fails before the change.

## 3. Captures

```sh
TEST_RUNNER_ISLANDCAST_SNAPSHOTS="$scratch/captures" \
  native test -only-testing:IslandcastTests/ViewSnapshotTests
```

This writes `pill.png`, `launcher.png` and `settings.png` at 2x. Each is the surface's real root view, rendered offscreen by `ViewSnapshot` in `native/Tests/ViewSnapshot.swift`: dark, a fixed size, the fixed data of `LiveIsland`, no animation, drawn as the active window. The same input gives the same pixels on one Mac. Fonts, the accent colour and the system version differ between Macs, so compare captures made on the same Mac.

A capture shows the solid surface, the one the app draws under Reduce Transparency. Glass samples whatever lies behind a window, so it has no fixed pixels; judge glass in the running app.

For a state the three captures leave out, add a case to `native/Tests/ViewSnapshotTests.swift` that puts the fixed data in that state.

Done when every state the change touches has a capture and you have opened each one and looked at it.

## 4. Critic pass

Run two rounds, and a third only when the second still finds an `introduced` blocker. Follow the **Reproducible Critic Ledger** protocol:

1. Start a fresh critic: a subagent or session that has seen neither the diff nor your reasoning. Use the `ui-review` skill where it is installed.
2. Give it the 2x captures and the same states of the reference (`AGENTS.md`: Tinycast for launcher/Settings, `docs/features/island.md` for the pill), plus [motion.md](motion.md).
3. Restrict findings to gaps missed by static lint (`check-tokens.py`): visual alignment, hierarchy, focus flow, contrast on the macOS 14 solid surface, motion continuity, and generic SwiftUI boilerplate not present in the reference (such as stacked `GroupBox` walls in `native/Islandcast/Settings/SettingsView.swift`).
4. Require the critic to check parallel branch divergence against the target base branch and open every cited `file:line` and capture image before ruling.
5. Format every critic report using this exact ledger:
   - **Verdict**: `Approve` or `Block` only (numeric scores or ratings are forbidden).
   - **Findings**: numbered items, each tagged `introduced` or `pre-existing`, severity (`blocker` or `note`), exact `file:line` or capture state, and an exact reproducible `verify` command for every blocker.
   - **Coverage**: files, states, and 2x PNG captures opened and inspected.
   - **Considered but Rejected**: candidate concerns verified and dismissed with evidence.
   - **Unknowns**: checks or live visual states not run, labelled `Not verified`.
6. Fix every `introduced` blocker (or record why a finding stays) and re-capture.

Done when a round ends with Verdict `Approve` and zero open `introduced` blockers, or after round 3 with every remaining ledger item recorded in the PR body.

## Gotchas

Traps that cost someone a debugging session. Add one bullet when a step here misleads you, with the issue or pull request that shows it.

- **A shared `NSView` in an `NSViewRepresentable` gets detached (#253).** SwiftUI can build a second host for the same representable and free either one later; the view then leaves the window and typing goes nowhere. Move the view only to a host that is mounted in the window, and keep no host alive: see `SearchEditor.mount`.
- **Live readings leak into tests (#255).** Disk and battery notices read the Mac that runs the tests; their badge widens the pill and takes clicks. Give every source fixed data, replace everything that leaves the app with a recorded stub, and wait on state with `settle`, never on a sleep or the clock.
- **`NSHostingView` has no accessibility children in-process (#255).** SwiftUI builds the tree only for an assistive client. Set `AXEnhancedUserInterface` on `NSApp` for the test and clear it on teardown; `element` and `LiveIsland.stop` do both.
- **SwiftUI accessibility proxies do not adopt `NSAccessibilityProtocol` (#255).** They answer its selectors anyway, so read each by method name. `List` sidebar proxies answer only the older `accessibilityAttributeValue:`.
- **Settings swallows the first click (#255).** The test runner is inactive, so the Settings window takes the first mouse click to activate itself. Trigger its controls with `accessibilityPerformPress()`, the `AXPress` action: `press` in `LiveIsland.swift`.
- **`SettingsView.swift` is read as text by a Rust test.** `island_settings_search_target_is_in_the_rendered_tab` in `crates/facade/src/native/tests.rs` includes the file and looks for `.jump("System Monitor", state: state)` inside `IslandPagesSettings`. Run `cargo test -p islandcast-facade --locked` after every change to that file.
- **Glass and blur do not render offscreen.** `InterfaceSurface` comes out empty in a capture unless Reduce Transparency is set in the view's environment, which `ViewSnapshot` does.
- **A field's placeholder comes out too bright in a capture (#275).** A plain `TextField` placeholder with the secondary ink is drawn near the text's brightness offscreen. Read its ink from the field's `placeholderAttributedString`, as `testSettingsFieldHasADimPlaceholderAndAWhiteCaretAndSelection` does, and judge it in the running app.
- **A reused search editor draws higher.** A `SearchEditor` that held text in one host keeps that host's frame in the next, and the query sits about 5 points too high in the second capture. Take each launcher capture from a panel of its own, as `surfaces` in `ViewSnapshotTests.swift` does.
