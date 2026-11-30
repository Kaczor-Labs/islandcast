# Display & Sound

The backend lives in `crates/core/src/display_sound` and `crates/mac/src/display_sound`. These adapters are available to Settings and the island presenter when those surfaces wire up the feature.

## Invariants

- The Display Brightness, Extra dimming, Stop Apple Music opening on media keys and Volume in Island preferences start on. Each is saved independently. The caller passes the directory for `display-sound.sqlite3`. Display levels, media-key attribution and parked volume last for the session.
- Display rows follow Quartz enumeration order and pair a display number with its UUID. Display names can repeat. An empty successful enumeration is distinct from a missing live list. Slider values clamp to the supported range, reject non-finite numbers, show the latest request while writing and settle to the confirmed level. A settings write only updates its row.
- Extra dimming uses a static, click-through AppKit shade with a 5% picture floor. Switch-off, sleep, disconnect and adapter drop remove shades. Wake or reconnect reapplies a remembered shade at 25% picture output or brighter. Use an event-driven refresh, with a 500 ms settle after display changes and 3 s after wake. Clear a disconnected display's shade on receipt of the disconnect. Keep Settings and the island above the shade using their window levels.
- The public macOS display route in this backend controls picture dimming. Physical brightness remains with macOS or the display, and unsupported CoreAudio operations return to macOS. An explicit `BrightnessKeys::ExternalPicture` policy can route brightness keys over external screens to their shade. System backlight, DDC/CI and monitor-speaker control would need a proven public hardware route.
- Accessibility gates the event tap. Settings sliders and CoreAudio listeners work independently of the tap. Transport keys pass through. The launch blocker spends only the qualifying initial down on Music or iTunes within two seconds, with a valid process and only older manual gestures. A rejected force quit followed by a rejected normal quit produces a four-second failure notice.
- An owned level-key down includes its repeats and release. Option–Shift uses the fine grid. Unmodified F14/F15 use the brightness route when both system shortcuts allow it. Process owned presses outside the tap, discard cancelled work, and replay an unsuccessful press with the original modifiers and a tag that bypasses the tap.
- Read volume through virtual main, main or the sorted stereo controls exposed by the default device. Step operations confirm actual changes with bounded readback and stop on output changes. On a successful volume increase with a refused unmute, report the actual muted state. Feed CoreAudio observations and writes through the same serial owner to suppress duplicate feedback.
- Both kinds of level use one latest value and a one-shot 1.5 s expiry. A mute fills 0%. Pass explicit volume actions to `AudioLevels::run` independently of the Volume in Island switch. Volume observation stays quiet on first read and on default-output changes alone. The presentation deadline is independent of the island's current surface or location.

## Integration

- Load preferences with `Preferences::open`, `read` and `write`. Index settings labels and queries with `Toggle::search`.
- Start `KeyTap` only when key features are enabled. Use its passive mode for the Music blocker alone. Feed key events through `MusicBlock::observe` and `MediaKeys::route`, and drain `MediaKeys::next_press` outside the tap. Keep AppKit writes on the main thread and run CoreAudio readback on a serial worker.
- Use `WorkspaceEvents::watch_displays` for lifecycle and `watch_music` for system player launches, and `AudioChanges::refresh` to rebind listeners when the output changes. Feed workspace gesture evidence into `MusicBlock::gesture` before judging the launch. On tap loss, reset owned keys and disarm the music trigger.
- Only visible results need an expiry deadline. The backend has no idle polling. With a future frontend connected, verify shade stacking in full-screen Spaces, HDR, sleep, hot-plug and capture in a guest, and measure clear and shaded idle using the island's 61-sample release measurement.

The release scope excludes noise control, last-player resume, XDR brightening, keyboard-backlight feedback and microphone or input-source feedback.
