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

This skill implements a borderless overlay panel aligned to the top edge of the screen. On displays with a hardware notch, the resting island tucks cleanly behind the physical notch cutout and expands downward with concave Bezier ear curves. On external and notchless displays, the panel stays pill-first as a compact floating pill aligned to the menu bar's bottom edge.

## Architecture

1. **`NotchWindow` (`NSPanel` subclass)** -- borderless, transparent, `.nonactivatingPanel` window placed relative to the top edge (`CGShieldingWindowLevel` on hardware notches, `.floating` below the menu bar on external displays).
2. **`NotchShape` (`SwiftUI Shape`)** -- draws the expanded notch silhouette with animatable `topCornerRadius` concave ear curves and convex bottom corners.
3. **Overlay content** -- dark tokenized fill using `RoleTokens.islandSurface` and system foreground semantics (`native/Islandcast/Design/`).

## Reference Files

- `references/NotchWindow.swift` -- NSPanel positioning and window lifecycle helper
- `references/NotchShape.swift` -- Dynamic Island shape with `AnimatablePair` corner radii

## Content View Pattern

Use pinned design role tokens in `native/Islandcast/Design/` and respect `@Environment(\.accessibilityReduceMotion)` instead of hardcoded colors, font sizes, or spring numbers:

```swift
struct NotchContentView: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var isVisible: Bool

    var body: some View {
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
        .animation(reduceMotion ? nil : .easeOut(duration: InterfaceDesign.shrink), value: isVisible)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }
}
```

## Interruptible Transition Choreography

Drive open and close choreography through retargetable frame transitions (`PanelTransition`) rather than timed timer queues, so toggling mid-flight reverses cleanly without extra idle wake-ups.

**Open:**
1. Make the non-activating panel visible without stealing focus for the resting pill.
2. Expand width and height using a retargetable frame transition (`PanelTransition`) driven by the pinned grow timing token in `native/Islandcast/Design/` on display-link frames only while moving, or snap immediately when Reduce Motion is enabled.

**Close (exit-before-enter):**
1. Collapse expanded body content synchronously when closing begins so inner content unmounts cleanly before the outline shrinks.
2. Shrink the outline back toward the resting pill using the pinned shrink timing token in `native/Islandcast/Design/` (or snap immediately with Reduce Motion).
3. If the user reopens mid-shrink, reverse the transition cleanly from its current interpolated frame instead of restarting or ordering out early.
4. Keep mouse clicks pass-through (`ignoresMouseEvents = true`) outside active interactive bounds and return keyboard focus on launcher dismiss.

## Top-Edge Placement Across Displays

Islandcast is **pill-first on notchless displays**: anchor the resting pill at the top center just below the menu bar on external and notchless screens.

```swift
var hasNotch: Bool {
    guard let screen = NSScreen.main else { return false }
    return screen.safeAreaInsets.top > 0
}
```

| Display | Horizontal Origin | Vertical Origin | Resting State | Window Level |
| ------- | ----------------- | --------------- | ------------- | ------------ |
| Hardware notch (`safeAreaInsets.top > 0`) | Centered in `screen.frame` | Flush to `screen.frame.maxY` | Tucked behind hardware notch, expands downward | `CGShieldingWindowLevel()` |
| Notchless / external display | Centered in `screen.visibleFrame` | Resting below menu bar (`screen.visibleFrame.maxY - size.height`) | Top-edge Dynamic Island pill, expands outward/downward | `.floating` |

## Guidelines

- Fill with `RoleTokens.islandSurface` on solid fallback surfaces (macOS 14–25 and Reduce Transparency) and ensure primary contrast holds on that opaque surface first.
- Keep resting pill text compact (`lineLimit(1)`), and animate frame bounds rather than blurring or scaling content.
- Stop display-link callbacks immediately when motion settles to preserve zero idle wake-ups.
