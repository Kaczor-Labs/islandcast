# Snippets

Snippet Settings manages Markdown files. Keyword expansion uses the same [placeholder language](placeholders.md) as Quicklinks and works independently of launcher visibility.

## Library

- The library starts empty and keyword listening starts off. Store enablement and the folder choice separately from Markdown. Changing the folder reloads the selected directory without moving files.
- Load only nonhidden regular Markdown files directly inside the directory, including symlinks to regular files. Plain Markdown uses the filename as the display name. Strict optional frontmatter holds name, keyword, enabled, confirmation and pin.
- Report unreadable files independently of readable neighbors. Reload the directory after a 150 ms debounce. External renames yield new path identities.
- Preserve the exact body, including a blank body, surrounding whitespace and line endings. Trim names and keywords on save. Duplicate names get distinct paths. An edit retains its path and a conflicting revision blocks editing or deletion.
- Create without overwriting an existing path. Serialize Islandcast writers, write to a temporary file before committing, and recheck the original bytes immediately before replacing or deleting.

## Expansion and delivery

- While enabled and eligible, match the longest case-insensitive suffix, then the first path. One grapheme can start expansion. Keep at most 256 recent graphemes. Backspace removes one without matching. Clear on real navigation or focus changes and after more than 15 seconds of inactivity. Ignore tagged synthetic input.
- Require the active session and Accessibility for the listen-only tap. Use captured clipboard, selection and clock through one argument prompt. Pause matching while that prompt is open and invalidate pending work after cancellation or newer input.
- Before replacing the trigger, verify the target, field value and selection. When the trigger has yet to reach a short field, allow up to eight checks at 5 ms intervals. Perform one text replacement and verify the resulting text and caret. Internal editors can implement the same contract with their own undo.
- Refuse a changed, secure or unsupported target. A field that cannot replace the selection in one write keeps the original keyword. Expansion can request confirmation only after verified insertion.
