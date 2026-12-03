# Mac Tools

**Settings → Mac Tools** has six Finder switches, **Undo All** for them, and Touch ID for sudo. The launcher has **Mac Tools**, which opens the page, and **Mac Tools: Undo All Finder Tweaks**, which opens the page and runs Undo All there.

| Switch | Where | On writes |
| --- | --- | --- |
| Show Finder path bar | `com.apple.finder` `ShowPathbar` | `true` |
| Show all filename extensions | `NSGlobalDomain` `AppleShowAllExtensions` | `true` |
| Show hidden files | `com.apple.finder` `AppleShowAllFiles` | `true` |
| Skip warning before emptying Trash | `com.apple.finder` `WarnOnEmptyTrash` | `false` |
| Save to disk by default instead of iCloud | `NSGlobalDomain` `NSDocumentSaveNewDocumentsToCloud` | `false` |
| Show ~/Library folder | `hidden` flag on `~/Library` | `chflags nohidden` |

The rules live in `crates/core/src/mac_tools` behind two traits, `PreferenceBackend` and `SudoTouchIdBackend`, and are tested with fakes. `crates/mac/src/mac_tools` implements them with `defaults`, `chflags`, `killall` and `osascript`.

## Invariants

- Nothing runs in the background. The page asks for one reading when it is first drawn and when the Settings window comes forward; a switch, Undo All, Touch ID and the launcher commands each run once on a background thread. There is no timer and no polling.
- Every tool runs in its own process group with a 10 second limit, then SIGTERM, then SIGKILL two seconds later. Both pipes drain on their own threads, and a pipe a leftover grandchild holds is given up on after two seconds. The administrator prompt gets 5 minutes, because it waits for a person.
- The journal is `mac-tools-journal.json` in Application Support. Each entry keeps the place, the value before Islandcast's first change (or that the key was absent) and the value Islandcast wrote last. `.GlobalPreferences`, `-g` and `-globalDomain` are stored as `NSGlobalDomain`, and the first entry for a place wins.
- A change saves the journal first, then writes, then reads the value back with `defaults export`. A value the system did not keep is written back as it was, the journal is put back, and the page says so.
- Putting a switch back to its original value writes that exact value, or deletes the key when it was absent, and removes the entry.
- A journal that can't be read blocks every write and is never overwritten. A value a configuration profile forces, and a second change while one runs, are refused. A dictionary, array, date or data value is refused because it couldn't be restored.
- Undo All puts back every entry whose current value is still Islandcast's. A value changed again outside Islandcast is left as it is, and a value already back at its original is forgotten; both leave the journal. Finder relaunches once per change or batch, and only for the four switches Finder reads at launch.
- Touch ID for sudo is read from `/etc/pam.d/sudo_local` without rights. It is on when a line that is not a comment reads `auth sufficient pam_tid.so`. Enabling uncomments the first commented Touch ID line or appends one; disabling comments the active lines out; every other line stays.
- The administrator prompt appears only after a click on Enable or Disable. The root command writes a staged file beside `sudo_local`, sets `root:wheel` and mode 644, and renames it over `sudo_local`. The content is one single-quoted shell word, and the command reaches AppleScript as an argument, not inside its source. `/etc/pam.d/sudo` is never touched. A canceled prompt shows no message.

## Platform coverage

`cargo test -p islandcast-core` covers the journal, polarity, read-back rollback, Undo All, the property list reader and the `sudo_local` rules. The real `defaults`, `chflags` and `osascript` calls need a check on a Mac.

## Native host

The native host exposes explicit snapshot, switch, Undo All and Touch ID requests. Finder requests share the existing journal and managed preference check. A damaged journal refuses a Finder write before the backend reads or changes preferences. The host opens no preference observer and starts no work at app launch.
