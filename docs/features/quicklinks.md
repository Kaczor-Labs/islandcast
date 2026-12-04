# Quicklinks

Quicklinks are saved destinations with an optional app, icon, shortcut and template. Settings owns authoring, the root launcher owns cross-kind ranking, and an enabled shortcut can request arguments even when its row is hidden from the root.

## Library

- A new library is empty. The feature starts off, root visibility starts on, and browser deletion starts with confirmation. Settings always confirms deletion.
- Every row has a stable UUID. Editing preserves creation time, enabled state, bindings and usage. Keeping a pin preserves its time. Pinning again appends to the pinned block.
- Settings lists disabled rows and filters by name or saved destination. Browser search filters enabled rows by name. Root visibility affects only the root slice. The macOS name comparator gives the browser a localized order, with pinned rows oldest first and UUIDs breaking ties.
- Trim names and links, reject blank values, NUL and case-insensitive duplicate names. A template with a brace pair may defer destination validation until opening. Two manually created rows may share a destination.
- Duplicate the authored row under a unique copy name without its identity, pin, bindings or usage. Delete the row and its metadata in one SQLite write. A missing row during editing leaves the draft with the caller.
- Persist in the caller's application data directory. Unreadable databases stay in place. The `storage` feature owns bundled SQLite, and the macOS activation types build without it.

## Opening and transfer

- Determine missing arguments before reading selection for the open, except when the shortcut is configured to seed its first free-text argument from selection. A field is optional only when each occurrence has a default. A blank field falls back per occurrence. A supplied choice must match one of the field's options. A one-time default-handler override survives prompting.
- Resolve the expanded link as a local path, web address, network address or deeplink. Local paths must still exist. Internal routes dispatch in process and cannot chain another quicklink. A missing configured app enables one retry with the default handler.
- Copy uses the saved template verbatim. Finder reveal is available for existing local paths without placeholders.
- Root opens that pass the launcher’s argument checks add 100 to the usage score, which halves every ten days down to 1. Keep at most three distinct folded terms, each at most 64 graphemes, for up to 17 days. The category name is never learned.
- Export all authored rows as version 1 JSON with RFC 3339 dates. Core's `Quicklinks::export_to` writes and syncs a temporary file beside the chosen destination before replacing the destination in one rename. Replacing a regular file preserves its permissions. Import that envelope or a bare array with fresh UUIDs. Check both name and destination before consuming either. Report invalid rows separately from duplicates and commit additions together.

## Scope

- macOS provides the opener, clipboard, Finder reveal, shortcut registration and Accessibility selection. The caller provides a captured editor and handles navigation, prompts, app selection and shared launcher ordering.
- Core tracks the current text action. Cancelling or starting another action invalidates pending selection and stale open results. Selection first uses Accessibility text or a readable value and selected range. If empty, activate the target, snapshot the pasteboard and post one targeted copy. Check the change count every 25 ms for up to one second and restore the snapshot after reading the changed pasteboard. An unchanged board supplies no selection.

## App surfaces

- Settings manages the library, behavior, shortcuts and JSON transfer. The launcher exposes Create Quicklink, Search Quicklinks, Import Quicklinks and Export Quicklinks when the feature is listed.
- The same activation path serves a root row, the quicklink browser and a global shortcut. A shortcut can still open a row hidden from root search.
- The browser uses the launcher header and groups pinned records above Quicklinks. Hide from Root Search writes the row's Show in root search preference and retains the browser row.
- A selected root quicklink with placeholders puts its fields beside the query. Tab moves between those fields and the search. Return opens the quicklink with the values entered there.

## Native host

The native launcher opens saved quicklinks and gathers arguments before requesting selection. It can read a nonsecure selection from any focused Accessibility element, including web content and PDFs. The Quicklinks Settings page and launcher use the same Rust writer and importer for JSON transfer. A successful root request updates the launcher's shared ranking. Cancelling an argument prompt leaves the destination and ranking untouched.
