# Emoji & Symbols

The picker backend lives in `crates/core/src/emoji`. It can build the local catalog without macOS or network access. The macOS adapter matches preferred languages, captures the target application and delivers the selected text. The launcher owns command visibility, aliases, shortcut registration, picker lifetime and Settings views.

## Launcher and Settings

- Search Emoji & Symbols opens the picker inside the launcher. Settings › Features › Emoji & Symbols shows the command's alias, global shortcut and visibility in that order. The shortcut is unassigned by default. It toggles the picker from another app or from the launcher. Escape clears the query first, then goes back to the original launcher search or closes the picker. Backspace on an empty field goes back to the launcher. Tab carries the picker search back to the launcher. Opened over a feature's screen, such as Search Quicklinks, the picker covers it and going back returns to that screen with its field focused.
- The category menu (⌘P) filters the grid. Actions (⌘K or right-click) shows the current glyph's name and the available paste, copy, pin, reorder and zoom actions. A click selects and a double-click pastes. The menu and the picker have separate search fields.
- The header's chevron returns from the picker to root search.
- Settings offer five column-count previews and six skin-tone samples. ⌘+/⌘− change the open grid, and ⌘0 restores the configured count. ⌘. toggles a pin and ⌥⌘↑/↓ moves a pinned glyph. ↵ pastes, ⌘↵ copies and ⌥↵ pastes without closing.
- Catalog construction runs off the UI thread after launch. Render only the visible grid rows and a small margin. The launcher captures its external paste target before it takes keyboard focus, and reuses it when the picker opens from within the launcher.

## Catalog and search

- Catalog order is stable. The bundled records contain Emoji 17.0 and the curated text symbols. A base glyph identifies each entry, pin and tally. For entries that accept a tone, use the same rendered glyph for the grid, clipboard and paste. The default tone preserves the base glyph.
- English is always indexed. The eight bundled keyword packs cover German, Spanish, French, Japanese, Korean, Portuguese, Russian and Simplified Chinese. macOS matches them against its preferred languages independently of the UI language. Japanese data includes hiragana readings.
- Fold case, accents and character width, normalize query whitespace and unwrap enclosing colons. Each keyword phrase has its own fuzzy match. A multiword query requires all terms at word starts. Exact names come first, followed by complete leading name words and exact keyword phrases. Literal phrases outrank scattered terms, and scattered terms in the name outrank terms assembled from the name and keywords.
- The 100 most-used glyphs receive bonuses from 100 to 1, ordered by count and then time of last use. Catalog order breaks remaining ties. The picker caps ranked matches at 320 before applying the filter.

## Picker rules

- An unavailable catalog yields the loading state. A loaded catalog with no matches yields the empty state. A blank query shows populated Pinned, Frequently Used and catalog sections in that order. The selected filter applies to both browse and search.
- Frequently Used shows the latest two rows of catalog glyphs at the current density, irrespective of total use counts. A glyph can appear both in a special section and in its catalog section during browse.
- A fresh picker uses the saved density, eight columns by default. Zoom stays between six and ten columns for the session, and Actual Size restores the saved density. Grid movement stops at its edges, follows visual columns vertically and clamps to the last cell of a short row.
- Removing the selected pin keeps the nearest remaining slot. When a recent glyph moves, selection follows it in that section. A pin move exchanges adjacent visible glyphs and leaves unknown pins in their slots.

## Storage

- `Store::open` uses `emoji.sqlite3` in the supplied directory. The core crate enables storage by default. The macOS adapter's standalone cross-check can build the picker types without SQLite. The store starts with no pins or use history and the default tone and density. Pins and history are independent. The picker command shortcut is in the same SQLite database. The launcher's alias and visibility use its shared preference store. Backup integrations can read and replace each list.
- Pins retain the user's order. Import and reload take the first 3,000 unique nonempty glyphs, and keep unknown glyphs for later catalog versions. History keeps the latest positive tally per glyph on import and retains up to 300 records.
- Pin writes that fail return an error and preserve the committed order. Recent use stays available in the session after a history write error, and the next successful use folds it into the persisted history. Each selected copy or paste adds one tally before attempting delivery.

## Delivery

- Enter with no selected glyph has no effect. Every copy or paste writes plain text with an internal clipboard-history marker and leaves the text on the clipboard. Copy has no Accessibility requirement.
- A normal paste closes the picker and requests activation of the captured app. After 80 ms it may post Command-V only to that saved process, while it is still live and frontmost. Keep-open paste keeps picker focus and may post to the saved process after 50 ms without activating it. A missing target, newer clipboard write or failed permission check suppresses the event. An eligible post asks macOS for Accessibility permission if needed.
- Tests use deterministic timestamps and fake delivery. Real clipboard writes, event posting and permission prompts require a GUI verification session.

## Data attribution

The bundled text is ported from the Tinycast catalog and keyword packs at the commit cited in their headers. The catalog includes derived Unicode Emoji and CLDR data. The following notice applies to that data. [Unicode Emoji](https://www.unicode.org/emoji/), [Unicode CLDR](https://cldr.unicode.org/)

```text
UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 1991-2026 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.

```

## Native host

The native launcher displays searchable glyph rows. It writes the rendered glyph with the internal history marker, waits the core's one-shot delay and rechecks the captured process and clipboard version. A cancelled paste leaves the copy available. The Rust store records the selection once before delivery.
