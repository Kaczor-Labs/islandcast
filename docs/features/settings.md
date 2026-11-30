# Settings

The gallery hosts the Settings window with fixed values for System Actions and Display.

## Invariants

- Settings use the kit's sidebar, navigation search and page layout. Other pages can show an empty state while their views are pending.
- System Actions shows one page switch and a table with editable aliases, shortcut fields and per-command visibility.
- Display uses the live island's level view for its brightness preview. The slider changes the preview in place.
- Edits stay in the gallery window for the session and do not write preferences or change system state.
