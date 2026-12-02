# Clipboard History polling

With History on and the session active, the native timer checks the general pasteboard's change count every 500 ms with 100 ms tolerance. It stops after 30 seconds without input once recognition and privacy purge work have cleared. If neither input monitor can be installed, the timer keeps polling.

Pointer input, key input when already observable, another app becoming active, opening the launcher, and system, screen or session wake can bring capture back. The first wake reads the change count against the last observed version and restarts the timer. Polling continues until both the system input clock and the time since the wake show 30 seconds of quiet. An inactive session has no timer or input monitors. Explicitly enabling History establishes a fresh baseline when the session becomes active.

Copies from Universal Clipboard or scripts during a quiet stretch are picked up at the next observed wake. If several arrive before that, History can capture only the latest content. Keyboard input in other apps is observable only if Accessibility is already granted. Without it, a keyboard-only copy after the timer stops waits for an observable wake such as moving the pointer, switching apps or opening the launcher. A second copy before that wake replaces the first. History adds no privacy permission prompts.

The native shell reads the existing history preference without opening a writable store. The monitor publishes pasteboard version changes to the host. Content capture, storage and recognition are wired with the native Clipboard and Files port (#205).

An earlier clean History-on measurement recorded 20.0 total process wake-ups per minute and 0.0 idle wake-ups per minute (IDLEW). Mac measurements for the changes described here are unverified.
