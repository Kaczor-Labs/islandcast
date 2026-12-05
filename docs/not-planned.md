# Not planned

Decided, so do not propose or build these.

- A glass, blur or refraction effect of our own. Glass is the system's native material, never a hand-made one.
- An Xcode dependency in the Rust crates. They build with Cargo alone; only the native app is an Xcode project.
- A crate, trait, config layer, async runtime or plugin system before real code needs it twice.
- Custom components, a theme of our own or a design system, until the owner decides the design. The native app uses stock SwiftUI and AppKit controls and is dark, with native glass on macOS 26 and newer and solid surfaces on older systems down to macOS 14.
- On Linux, anything but stock GTK4 controls and the compositor's blur. Glass there is Hyprland's blur behind the island, never a blur of our own.
