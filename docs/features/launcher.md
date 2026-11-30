# Launcher

Press Control–Option–Command–Shift–Space to open the launcher. The search field takes keyboard focus. Type to filter installed apps, use Up and Down to select a result, and press Return or click a row to open the app. Press Escape, click outside, or press the shortcut again to return to the pill.

## Invariants

- The expanded panel shares the pill’s horizontal centre and top edge on the first external display. Both surfaces stay hidden when there is no external display.
- The launcher is a non-activating panel. It becomes key while open and relinquishes the keyboard when dismissed. Islandcast stays out of the Dock.
- The outside-click monitor observes mouse clicks only and is removed whenever the launcher is hidden.
- The macOS shortcut uses the public `RegisterEventHotKey` registration API. It requires no Accessibility or Input Monitoring permission. Catalog discovery and launch use public Apple APIs and read application bundles in standard Applications directories.
- Bundle paths identify rows across searches. Case-insensitive exact, prefix and substring matches rank ahead of matches with gaps. Names and paths break ties, including for an empty query. The first result is selected after every search. An empty result list cannot launch an app.
- Return and row clicks both use the stock list’s confirm event. The panel closes before the selected bundle opens.
- Search runs synchronously on the in-memory catalog. The stock input uses a steady caret so that waiting with the launcher open adds no periodic work. Opening, closing, display changes and input drive all updates. Measure idle with the launcher both closed and open.
- The resting pill keeps its transparent GPUI window and system blur. The launcher uses GPUI Kit’s root and stock components with the default dark theme.
