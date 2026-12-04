# Dictation

Dictation transcribes speech on the Mac with the same Parakeet Ultra installation used for download transcription.

In Settings, open Dictation, enable it and record a shortcut. Use Manage Model to install Parakeet Ultra if needed. Grant Accessibility to paste into another app.

## Invariants

- Dictation starts off. Enabling it is consent to register a shortcut. Recording still needs a recorded chord, an installed model and macOS microphone permission. Opening Settings and launching the app never request microphone access.
- All Dictation preferences live in a separate local file. Backup exports exclude it and restores preserve only the existing local file. An imported backup cannot arm the microphone. The crash recovery snapshot is local as well.
- A toggle chord starts on the first press and finishes on the next. Hold to Talk starts on press and finishes on release, and ignores presses while recording. A release that never arrives, because a permission prompt, Secure Input, the lock screen or sleep took the keyboard, never blocks the next press. Clicking the recording pill finishes. Clicking the transcribing pill or pressing the chord again during transcription cancels. Disabling Dictation or opening its shortcut recorder cancels the current session.
- Audio stays in memory as mono 16 kHz Float32. Capture ends after at most 4,800,000 samples or five minutes of active capture. Model inference splits long audio near quiet passages without losing or repeating samples. Only the text can reach the clipboard or the selected field.
- A capture shorter than 1,600 samples finishes with an empty result. It never writes to the pasteboard or target field and does not load the model.
- Dictation reserves speech at the start of capture. The app's speech coordinator raises its generation, invalidates pending model preparations and cancels any active HTTP or download transcription. The current lease stays with its worker until a terminal acknowledgement or confirmed worker death. The coordinator grants Dictation one inference lease after capture ends and the preceding worker releases its lease.
- Delivery rechecks the session token, the speech generation and the paste target. A cancelled or superseded session cannot paste or copy a queued result. Paste only targets the app and text field captured at the start if the app and any available focused element still match. Readable caret context adjusts spacing and capitalization. Copy always uses the plain transcript, including when Paste and Copy cannot paste.
- Dictation lowers supported software output volume to 10% of its original value. The device UID and both volumes are saved before changing hardware. A refused write leaves no snapshot. After the write the snapshot keeps the level the output settled on, so outputs with few volume steps restore too. A normal stop, cancellation, quit or later launch restores the same output if its level is within one percentage point of that saved level. A user volume change is left alone. A missing output keeps the snapshot for retry.
- Recording and Transcribing use the resting pill below volume feedback, alarms and notices, ahead of countdowns and background activity. The countdown's refreshes stop while Dictation covers it. Dictation has no repeating idle timer.

## Reference and Phase 1 boundaries

The reference source is Tinycast at commit `c2690533874e`.

- Consent, shortcut and destinations are based on the reference source `Tinycast/Features/Dictation/Settings/DictationSettingsView.swift:15`, `Tinycast/Features/Dictation/Model/DictationMode.swift:3`, `Tinycast/Features/Dictation/Model/DictationDestination.swift:3` and `Tinycast/Features/Dictation/Service/DictationCoordinator.swift:113`. Phase 1 uses a registered chord and the existing recorder. Modifier-only and double-tap shortcuts, Globe-key detection, Return and Escape controls outside Settings, standalone confirmation and a separate Permissions page are out of scope. Microphone permission is requested from a recording action. Paste destinations can request Accessibility from Dictation Settings.
- Capture, chunks and insertion follow the reference source `Tinycast/Features/Dictation/Service/DictationCapture.swift:36`, `Tinycast/Features/Dictation/Model/DictationAudioChunks.swift:69`, `Tinycast/Features/Dictation/Model/DictationTextFormatter.swift:61` and `Tinycast/Features/Dictation/Service/DictationInsertionContext.swift:6`. Phase 1 uses the default microphone and transcribes after capture. It defers the AI Chat composer mic, live chunk streaming, overlap and echo removal, and custom microphone selection. It has no recording cues, transcript history, text cleanup model or sharing server.
- Volume recovery follows the reference source `Tinycast/Features/Dictation/Service/DictationAudioDucker.swift:45` and `Tinycast/Features/Dictation/Model/DictationVolumeSnapshot.swift:3`. Phase 1 applies one volume change to a writable main or virtual main control and restores it immediately. It skips fades, Bluetooth cue timing and devices without writable main volume.
- Settings reuses the existing model download and remove controls under Downloads. Phase 1 supports Parakeet Ultra only, deferring Qwen3-ASR and its language hints. The native app keeps capture and delivery in the host and runs inference in a speech worker with one granted lease per transcription job. The worker exits at completion by default, pending a decision after the worker lifetime benchmark. See the reference source `Tinycast/Features/Dictation/Settings/DictationSettingsView.swift:87` and `Tinycast/Features/Dictation/Model/DictationIdleRelease.swift:3`.
- The resting pill uses static recording and transcription labels. Phase 1 skips the standalone visualizer, frequency bands, processing animation, session ticker, cleanup and delivery scenes, display pinning and a pill over the open launcher. See the reference source `Tinycast/Features/Dictation/Service/DictationSpectrum.swift:4` and `Tinycast/Features/Dictation/UI/DictationPanel.swift:53`.


## Native host and worker

The native host reserves one Dictation session before accepting microphone PCM. The microphone action and pill controls are wired in a later slice. The host accepts bounded PCM blocks, stops accepting samples at 4,800,000, restores the output on finish or cancellation, and checks for a crash snapshot at startup even when Dictation is off. Shortcut loss and mode transitions use the existing core session rules.

The host sends mono 16 kHz Float32 little-endian frames to its headless worker after granting a lease tied to that worker PID. One worker loads the installed model for one job and exits. A terminal reply or reaped worker death ends the lease. Delivery runs in the host, checks the session and generation, and targets the captured app and available focused field. It attempts native replacement and uses targeted typing when the field is unreadable. The copy destination uses the plain transcript.

The headless subprocess fixtures cover competing downloads, preemption, stale results, cancellation and app or worker death. The native facade tests cover bounded capture, a cancelled and replaced session, and a short utterance. Core tests cover a lost release and the Mac volume tests use a fake output for crash recovery.

## G8 worker lifetime measurement

D4 keeps exit on completion as the default. Compare that lifetime to one owner-selected, bounded grace interval in release builds with the installed Parakeet Ultra model. Use the same signed build configuration, Mac, OS, power mode and deterministic PCM fixture for both runs. Record the interval and repetition count. Use headless input to avoid measuring microphone permission or GUI interaction.

Measure cold runs after the previous worker is gone and repeated runs inside and just beyond the grace interval. Record worker spawn, model load, last PCM, terminal acknowledgement and process exit using monotonic timestamps. Report end-of-capture to result latency, median and tail latency, and the extra resident memory in MB × seconds over exit on completion. Sample the worker resident set from an external measurement harness, including the grace interval. Keep the fixture and raw series with the result. The fake-model tests establish correctness and leave the lifetime comparison open.
