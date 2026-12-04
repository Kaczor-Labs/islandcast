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
- Core sequences cancellable delivery, and the platform adapter supplies the target, keyboard events and clipboard. Refuse a changed or secure target. If native replacement is unavailable, post one targeted deletion per trigger grapheme, including joined emoji, and type short single-line expansions in Unicode groups of up to four UTF-16 units. For longer or multiline text, try a temporary plain-text paste before typing. Check generation and focus between event groups and restore the pasteboard only while its change count still belongs to the transfer. Expansion can request confirmation after delivery.

## App surfaces

- Settings manages the library, the default Copy or Paste action, root visibility and the Markdown folder. Changing root visibility leaves keyword expansion available.
- Root search finds a snippet by its name or its keyword. Return there always pastes; the default Copy or Paste action applies in Search Snippets.
- Search Snippets and Create Snippet open inside the launcher. Settings can also open the editor. Expansion captures its inputs before presenting argument fields. A field with options accepts only a listed choice.
- The browser puts Pinned above Snippets. The editor puts the template beside its name, keyword and options. Command–Return saves a named snippet.

## Native host

The native host listens for keyword input only when expansion is enabled and Accessibility is already granted. It rejects secure input and secure fields. It reads the captured editor and applies a replacement only after revalidating its value and selection. The snippet editor retains the revision Rust read when editing started.

The snippet folder watcher opens its descriptor with close-on-exec. If a pending keyword action becomes stale while loading placeholder history or expanding a snippet, the host closes that action's prompt in both Swift and Rust so matching can resume. An action can only close the keyword prompt it opened.
