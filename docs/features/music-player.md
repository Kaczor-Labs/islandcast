# Music Player

Shows what Music or Spotify is playing. While a track plays, the closed island shows a note glyph and the track's title; a click on it opens the Now Playing page. The page shows the app, the title, the artist and album, a progress bar with elapsed and total time, and Previous, Play/Pause and Next buttons. The launcher lists **Now Playing**, which opens the page, and **Play or Pause Music**, which toggles playback in the app the island last heard from.

It is off by default. Turn it on with **Settings → Island → Music Player in Island** (`musicPlayerEnabled` in `settings.json`).

Code: `crates/core/src/music` (the model, the scripts and what the pill shows), `crates/mac/src/music` (announcements and `osascript`), `crates/ui/src/music` (the page and the pill line), `crates/app/src/music.rs` (wiring).

The native host registers distributed notifications only while Music Player is enabled. Its page runs the two snapshots independently and keeps the permission and timeout result for each player. Closing the page cancels active snapshot processes and the visible redraw. A late snapshot cannot replace playback after reopening.

## Invariants

- Idle CPU is 0.0% while the switch is off, and while it is on with nothing playing, playback paused or stopped, or the page hidden. With the switch off no observer is registered and no launcher row is listed.
- Playback state comes from the apps' distributed notifications, `com.apple.Music.playerInfo` and `com.spotify.client.PlaybackStateChanged`. No timer polls an app.
- `osascript` runs only when the page opens (one read of each app) or the user presses a control or runs a launcher row. Each run is stopped after 2 seconds and never runs on the main thread.
- Every script starts with `if application id "…" is running`, so reading or controlling never launches a closed app. A control goes to one app only: the one last heard from, else the first one running.
- Elapsed time is the last sample plus the time since it, only while playing, and never past the track's length. A pause without a position keeps the interpolated position.
- The closed island shows the playing line only while the switch is on and the state is Playing. Paused, stopped or off hides it. Every other activity but the System Monitor's warning takes the pill first. See the [pill order](island.md#invariants).
- The page redraws once a second only while it is on screen and a track plays. The redraw stops when the page closes, the island closes or playback pauses.
- Another app's pause or stop does not replace a playing app; its play does.

## Permissions

The first read or control asks macOS for Automation access to Music or Spotify. Until the user answers, that run times out; the next one works once access is allowed. Without access, the page still follows the announcements.
