# File Search

File Search adds the **Search Files** command and shortcut. It is off until enabled in Settings. The palette opens on 20 recently modified personal files, switches to ranked results while typing, and previews the selected file beside the list. **Show in launcher** adds up to five file hits to root search. File favorites use the launcher's shared order and slots and remain searchable by name when that switch is off.

## Invariants

- Only the native adapter touches macOS. The crawler runs in a separate invocation of the same executable, before GPUI starts. Full Disk Access gates every build and search. Index files stay in app data and disabling File Search removes them.
- An index begins at the real paths of the configured search scopes. A nested scope stays in Settings but is folded into its parent at crawl time. The default is home. Clearing the scope list drops indexed hits. An explicitly typed local path can still open an existing location while the feature has access.
- The crawler uses bulk directory metadata and disables dataless materialization for its own thread. It skips mount points, ignore matches and hidden names unless enabled. A skipped directory's descendants are never crawled. The shipped ignore rules are combined with additions and removed defaults at runtime.
- The app maps a read-only snapshot with interned names, compact file rows and separate child ranges for directories. Opening checks section bounds and reads individual rows as needed. Older index formats rebuild automatically. A replacement is committed by rename only after the helper exits and the new snapshot validates. FSEvents replays from the event ID captured before crawling, then relists only affected directories. There is no filesystem polling.
- Event updates list directories and walk new subtrees without holding the live overlay lock. Searches see the last committed overlay while an event batch is being scanned. The watcher merges sorted names and keeps one owned name per changed row. If a batch would exceed the overlay limit, it requests a rebuild before committing. A single pending notification keeps the newest count and flags for the app.
- Name scores use folded substring matching, exact and boundary bonuses, path priors and shorter-path tie breaks. Two to eight terms can use word starts in ancestors for the terms absent from the filename. Those hits follow name matches. The type filter applies to recents and results.
- One search worker accepts the latest pending request. Changing the query or filter cancels stale computation and stale results cannot publish. Search, preview metadata, text sniffing and Trash run off the UI thread.
- Return opens a file or folder. Command-Return reveals it in Finder. Command-K opens the file's actions and Command-P opens the type filter. The native share picker keeps the palette in place. Dragging out offers copy only. PDFs, media and Quick Look use native preview surfaces. The player starts paused. Changing the selection hides the last file's native preview until the new file's inspection arrives, and trashing the last row clears it. Text sniffing reads only regular files. A file change keeps the cached Recent rows until File Search next opens and searches again, so a just-deleted file can show for a moment (the source refreshes them in place). Escape on a blank query goes back to the launcher, and with Escape set to close and pop to root it also hides the window; the Back control only goes back.
- Preferences, the command shortcut and file favorites travel with Settings backups. The index and Full Disk Access do not.

## References

Tinycast v0.17.0, commit `c2690533874e22df6bef89e8288b2e4e246bc258`. See `Tinycast/Features/FileSearch/` in the source.
