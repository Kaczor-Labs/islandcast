---
name: macos-notch-ui
description: >
  Add a Dynamic Island-style notch UI to a macOS app using AppKit NSPanel and SwiftUI NotchShape.
  Use when building or updating the notch overlay, notch extender, recording pill, or panel
  geometry and top-edge placement across notched and external displays. Covers NSPanel setup,
  concave Bezier ear curves, top-edge menu-bar alignment, and interruptible grow/shrink transitions.
  Does not cover Rust core logic, Launcher/Settings list layout, or static design-token rules.
---

# macOS Notch UI

This skill describes the borderless `NSPanel` and `NotchShape` pattern used for the Islandcast pill and panel. In Islandcast, `crates/core/src/island/mod.rs` (`pill_frame_with`) computes the resting pill frame per `docs/features/island.md`, and `IslandPanel` places the panel using that frame.

## Architecture

1. **`NotchWindow` (`NSPanel` subclass)** -- borderless, transparent, `.nonactivatingPanel` window placed at the top center of the screen without taking focus for the resting pill.
2. **`NotchShape` (`SwiftUI Shape`)** -- draws a silhouette with animatable `topCornerRadius` concave ear curves and convex bottom corners.
3. **Overlay content** -- dark tokenized fill using `RoleTokens.islandSurface` and semantic system foreground styles (`native/Islandcast/Design/`).

## Reference Files

- `references/NotchWindow.swift` -- reference NSPanel positioning and interruptible fade/orderOut lifecycle helper
- `references/NotchShape.swift` -- Dynamic Island shape with `AnimatablePair` corner radii

## Content View Pattern

Use pinned design role tokens in `native/Islandcast/Design/` (`InterfaceDesign.grow`, `InterfaceDesign.shrink`, `RoleTokens.islandSurface`) and respect both `@Environment(\.accessibilityReduceMotion)` and the `showsAnimations` preference instead of hardcoded colors, font sizes, or spring literals:

```swift
struct NotchContentView: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var isVisible: Bool
    var compactWidth: CGFloat = 200
    var compactHeight: CGFloat = 32
    var showsAnimations = true

    var body: some View {
        let duration = isVisible ? InterfaceDesign.grow : InterfaceDesign.shrink
        HStack {
            Image(systemName: "mic.fill")
                .accessibilityLabel("Recording")
                .foregroundStyle(.tint)
            Text("Recording")
                .font(.callout.weight(.medium))
        }
        .frame(width: isVisible ? compactWidth : 0)
        .frame(height: compactHeight)
        .background(NotchShape().fill(RoleTokens.islandSurface))
        .clipShape(NotchShape())
        .animation((reduceMotion || !showsAnimations) ? nil : .easeOut(duration: duration), value: isVisible)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }
}
```

## Interruptible Transition Choreography

Drive open and close choreography through retargetable frame transitions (`PanelTransition`) rather than timed timer queues, so toggling mid-flight reverses cleanly without waking an idle app.

**Open:**
1. Make the non-activating panel visible without stealing keyboard focus for the resting pill.
2. Expand width and height using a retargetable frame transition (`PanelTransition`) driven by the pinned grow timing token in `native/Islandcast/Design/` on display-link frames only while moving, or snap immediately when Reduce Motion or `showsAnimations == false` is active.

**Close (exit-before-enter):**
1. Collapse expanded body content synchronously when closing begins so inner content unmounts cleanly before the outline shrinks.
2. Shrink the outline back toward the resting pill using the pinned shrink timing token in `native/Islandcast/Design/` (or snap immediately when Reduce Motion or `showsAnimations == false` is active).
3. If the user reopens mid-shrink or mid-fade, invalidate any in-flight completion token (`transitionGeneration`) and reverse cleanly from the current frame instead of restarting or ordering out on a stale completion.
4. Keep mouse clicks pass-through (`ignoresMouseEvents = true`) outside active interactive bounds and return keyboard focus on launcher dismiss.

## Top-Edge Placement Across Displays

Islandcast computes pill placement in `crates/core/src/island/mod.rs` (`pill_frame_with`) following `docs/features/island.md`, using `CGDisplayIsBuiltin` (`built_in`) to distinguish built-in displays from external displays. Independently, `NSScreen.main.safeAreaInsets.top > 0` detects whether a built-in display has a hardware camera cutout for flush `NotchShape` overlay mode:

```swift
var hasNotch: Bool {
    guard let screen = NSScreen.main else { return false }
    return screen.safeAreaInsets.top > 0
}
```

| Display | Horizontal Origin | Vertical Rule (`pill_frame_with`) | Top Gap Formula | Window Level |
| ------- | ----------------- | --------------------------------- | --------------- | ------------ |
| External / notchless display | `floor(screen.x + (screen.width - width) / 2)` | Pill bottom edge sits on menu bar's bottom edge (`screen.maxY - topGap - height`) | `floor(max(0, menuBarHeight - height))` | `.statusBar` |
| Built-in display (`built_in`) | `floor(screen.x + (screen.width - width) / 2)` | Hangs just below menu bar, clear of any camera housing (`screen.maxY - topGap - height`) | `ceil(max(0, menuBarHeight))` | `.statusBar` (or `CGShieldingWindowLevel()` for flush `NotchShape` hardware-notch overlay) |

## Guidelines

- Fill with `RoleTokens.islandSurface` on solid fallback surfaces (macOS 14–25 and Reduce Transparency) and ensure primary contrast holds on that opaque surface first.
- Keep resting pill text compact (`lineLimit(1)`), and animate frame bounds rather than blurring or scaling content.
- Stop display-link callbacks immediately when motion settles to preserve zero idle wake-ups.
