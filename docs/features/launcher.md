# Launcher

The gallery opens the launcher inside the island's expanding outline. Search, results, shortcuts and actions use stock GPUI Kit controls.

## Invariants

- The opened surface floats below the edge with rounded corners and keeps the idle pill's horizontal center.
- Down on the initial blank search reveals Favorites and Suggestions. Search results and calculator answers use the same keyboard focus and footer. Selection changes leave the outline in place.
- Command-K opens the selected result's actions. Escape dismisses the menu before the launcher and restores search focus.
- The view consumes rows and answers supplied by its caller and emits semantic actions. The gallery handles them with sample feedback.
