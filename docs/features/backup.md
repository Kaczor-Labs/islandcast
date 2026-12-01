# Backup

Open **Settings → Backup** to export settings and local feature data as one `.islandcast` file. Choose that file to validate it and see what will be restored. **Restore and Restart** replaces the current settings and covered feature data.

The Not Included rows separate external files, rebuildable caches and macOS permissions, with an explanation on each row’s info button.

## Invariants

- The file is an AppleArchive with LZFSE compression. `manifest.json` names the Islandcast payload, format version, app version, creation date and file counts. The reader accepts exactly format 2 and checks the manifest against the staged files. App version is informational.
- The backup owns `settings.json`, `launcher-ranking.json`, `hyper-key.json` and the SQLite stores for Capture, Clipboard, Display & Sound, Downloads & Extras, Emoji, Keyboard & Mouse, Quicklinks and Window Management. It also carries local snippet Markdown and clipboard image blobs. When adding a store, update the backup inventory and round-trip test.
- Each database is copied through SQLite's online backup API. Committed WAL data is included in the standalone snapshot. WAL, shared memory and rollback journals stay out of the archive and are cleared from the paths being replaced. The stores are snapshotted independently.
- Clipboard image paths are relative to the store. Export leaves out a clip whose image is missing, removes its row from the staged history and reports the count; the rest of the backup goes out. A backup with a missing referenced image fails validation. Files linked from clipboard history, downloads, snippets in a custom folder outside the app's data folder, thumbnail and download caches, the boot-local Hyper Key recovery journal and macOS permissions stay on the original Mac.
- Extraction writes only recognized relative paths in a private staging directory. Links and special entries are refused before extraction. Ownership, modes and extended attributes from the archive are never applied. Files keep their modification times.
- Verify the manifest, settings, launcher ranking, database integrity, Quicklinks schema and records, and clipboard image references before offering restore. Opening, cancelling and failed validation leave the live stores alone. The pending restore owns the staged contents after confirmation, so changing the chosen file cannot change what gets restored.
- Clipboard history lives in `Clipboard`, the only place the app opens it. An archive whose history and images sit at the top level, the older layout, restores them into `Clipboard`; when an archive carries both layouts, the `Clipboard` copy wins.
- Apply at startup under the data lock, before any store opens. Lay out image and snippet files, then database snapshots, then settings and launcher learning. Install the complete directory in one swap. A failed install leaves the current directory in place. After a successful swap, the previous data directory stays beside the new one under a unique `.islandcast-before-restore-*` name for manual recovery. A restart interrupted after the swap cleans up the pending restore without applying it again. Startup also removes any `.islandcast-restore-*` stage a killed run left behind, and any `.islandcast-before-restore-*` replacement that was never swapped in.
- This is a full snapshot of Islandcast's covered data. An absent covered item restores to the empty or default state. Unrelated entries already in the app data folder are preserved, including snippet symlinks unless the archive supplies a replacement at the same path.
- Backups are manual. There is no scheduled export, cloud sync, third-party import or migration from another app's payload.

The backup rules live in `crates/core/src/backup` under the `storage` feature, the archive and directory swap in `crates/mac/src/backup`, and the Settings pane in `crates/ui/src/settings/backup.rs`. The app coordinates the file panels, staging and restart in `crates/app/src/backup.rs`.
