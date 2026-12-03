# Hot reload (dev only)

`native/HotReload/run.sh` builds a separate Debug app and runs it with [InjectionLite](https://github.com/johnno1962/InjectionLite) (MIT, pinned to commit `a74f69ece85789c565760a8fca2d6eb8bea57eda` in `native/HotReload/Package.swift`, its dependencies in `Package.resolved`). Saving a Swift file under `native/` recompiles that one file and rebinds its functions in the running app.

```sh
HOT_RELOAD_DIR="$(mktemp -d)" native/HotReload/run.sh
```

Save Swift files after the script prints `run.sh: hot reload ready`; a save before that line is lost. Quit with Ctrl-C or SIGTERM to the script: it stops the app and exits 0. Builds go to `HOT_RELOAD_DIR`, by default a folder in `$TMPDIR`. After a change to `HotReload.xcconfig`, clean that folder's build with the same `-xcconfig`: Xcode does not relink for it.

## Invariants

- Nothing from InjectionLite reaches the standard app. Only `run.sh` passes `HotReload.xcconfig` to `xcodebuild` with `-xcconfig`; `App.xcconfig`, the project, its schemes, `check-bundle.py` and `check-linkage.sh` never name it. `scripts/test-hot-reload.py` checks this.
- The dev app turns Hardened Runtime off, exports every symbol, builds with testability and uses its own bundle identifier `com.kaczor-labs.islandcast.hotreload`. It is ad-hoc signed and never shipped.
- It needs no privacy permission and no system setting. It reads and writes the same `~/Library/Application Support/Islandcast` folder as any Islandcast build.

## What reloads and what needs a rebuild

| Change | Result |
| --- | --- |
| A body, modifier or layout value in a SwiftUI view, a method body | Reloads in about 2 s |
| A stored property, a type's size or layout | InjectionLite blocks it; rebuild |
| A method signature, a new type that other files use | Rebuild |
| Rust code, the C ABI, `libislandcast_core.a` | Rebuild |
| `Info.plist`, entitlements, xcconfig, the project | Rebuild |

A reloaded view body shows on the view's next redraw: the next state change that makes SwiftUI call `body` again. The app has no hook that forces a redraw after a reload.

## Measured

On an Apple silicon Mac with Xcode 27.2, after a clean dev build, six one-line `.padding(.horizontal, N)` edits in `native/Islandcast/Island/IslandPanel.swift`, the first saved right after the ready line, reloaded in 2.03 to 2.27 s, mean 2.09 s, from saving the file to InjectionLite's `Hot reload complete` line. Compiling the file takes about 1.0 s of that.
