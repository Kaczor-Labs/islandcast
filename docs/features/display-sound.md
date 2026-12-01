# Display & Sound

Display & Sound in Settings controls brightness per display, extra dimming, the Apple Music launch blocker and the island volume overlay. It offers an Accessibility settings link when enabled key features need access. Extra dimming and the display sliders are under Display Brightness.

The launcher lists volume presets, Toggle Mute, Turn Volume Up, Turn Volume Down, Set Volume…, Sleep Displays, Play / Pause, Next Track and Previous Track. Set Volume starts at the current output level and applies only on confirmation. The launcher steps and picker keyboard use a 5% grid. System Actions settings can record or clear a global shortcut for every system action, these and the launcher's others. A shortcut does what the action's launcher row does, including the question an action asks first. Hiding an action from the launcher leaves its shortcut working; switching System Actions off unregisters them all.

The island shows the last level while it is resting, and a report below the launcher or Settings while a panel is open. On a built-in-only setup the report sits below the menu bar. System action messages use the same surface, and a new level replaces a message in progress.

## Invariants

- The Display Brightness, Extra dimming, Stop Apple Music opening on media keys and Volume in Island preferences start on and are saved independently. The caller passes the directory for `display-sound.sqlite3`. SQLite is enabled only through the core `storage` feature.
- Display rows follow Quartz enumeration order and pair a display number with its UUID. Display names can repeat. A successful empty enumeration is distinct from a missing live list. Slider values clamp to the row's range and reject non-finite numbers. The slider shows the latest in-flight request and falls back to the last confirmed value after a rejected write.
- Brightness uses DisplayServices first, then DDC/CI on external monitors, then software gamma. A readable DDC monitor uses the reported maximum. An accepted write with no readable response retains the learned scale, or uses 100 until a maximum is learned. A previously responsive monitor retries after 2, 5 and 15 seconds. A write invalidates an older retry.
- With Extra dimming, hardware rows range from −0.25 to 1. At and above zero the hardware changes, and below zero gamma scales the picture down to 5%. Software-only rows use 0 to 1. Settings and island feedback use the same normalized percentage.
- Capture the original gamma ramp before writing and relinquish ownership if the current ramp differs from the last written ramp. Restore per display, including during sleep, on disable and at quit. Retain the original curve when its display is absent or rejects restoration. Reconnect drops dimming below hardware minimum and limits software dimming to at least 25% picture output.
- Brightness and monitor speakers serialize on one display worker. Quit closes the worker, waits up to 500 ms for the lock and restores owned gamma. An in-flight operation restores on completion if quit closed the worker.
- Accessibility gates the event tap. Transport keys pass through. The launch blocker spends only the qualifying initial down on Music or iTunes within two seconds, with a valid process and only older manual gestures. A rejected force quit followed by a rejected normal quit produces a four-second failure notice.
- An owned level-key down includes its repeats and release. Option–Shift uses the fine grid. Unmodified F14/F15 use the brightness route when both system shortcuts allow it. Resolve brightness against the current displays on the worker, discard cancelled work, and replay an unsuccessful press with the original modifiers and a tag that bypasses the tap.
- Read volume through virtual main, main or the sorted stereo controls exposed by the default device. Step operations confirm actual changes with bounded readback and stop on output changes. On a successful volume increase with a refused unmute, report the actual muted state. Feed CoreAudio observations and writes through the same serial owner to suppress duplicate feedback.
- If CoreAudio cannot apply a media key, try the named or sole active external display for HDMI or DisplayPort audio. Persist a confirmed monitor level and mute by UUID. Reconnecting displays with a saved level get it back after link settle. A monitor that has never answered is skipped until a display change.
- Both kinds of level use one latest value and a one-shot 1.5 s expiry. A mute fills 0%. Pass explicit volume actions to `AudioLevels::run` independently of the Volume in Island switch. Volume observation stays quiet on first read and on default-output changes alone.

## Integration

- Load preferences with `Preferences::open`, `read` and `write`. Index settings with `Toggle::search`. Initialize `DisplaySpeakers` with `Preferences::speaker_levels` and `online_external_displays`, and persist successful speaker commands with `Preferences::write_speaker`.
- Start `KeyTap` only when key features are enabled. Feed input through `MusicBlock::observe` and `MediaKeys::route`, then drain owned presses through `Press::apply` on `MacDisplays` outside the tap. Collect screen snapshots on the main thread.
- Use `WorkspaceEvents::watch_displays` for sleep, wake and screen changes, `watch_music` for player launches, and `AudioChanges::refresh` for output changes. Feed gesture evidence into `MusicBlock::gesture` before judging the launch. On tap loss, reset owned keys and disarm the music trigger.
- Schedule the next one-shot deadline reported by brightness and speaker recovery. Display refresh settles for 500 ms, or 3 s after wake. Run hardware transactions on the serial worker and reschedule only when a deadline exists. Call `restore_before_exit` on quit.

The release scope excludes noise control, last-player resume, XDR brightening, keyboard-backlight feedback and automatic feedback for microphone or input-source changes.
