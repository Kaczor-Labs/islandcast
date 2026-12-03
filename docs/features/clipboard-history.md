# Clipboard History observation

The native monitor checks the pasteboard after key and mouse release, foreground application changes, launcher opening, and session or system wake. A key, click or activation schedules one check to allow the originating app to finish its copy. Enabling capture or returning to the active session establishes a fresh baseline. An inactive session removes the monitors and cancels pending capture checks. Screen and system wake leave a resigned session inactive.

macOS supplies no general pasteboard notification. With the keyboard monitor installed, a copy made while the system is quiet is observed at the next input, activation or launcher event. A later copy can replace that version first.

When History is enabled and the keyboard monitor is unavailable, the monitor checks every 500 ms with 100 ms tolerance in the active session. It retries the keyboard monitor without a permission prompt and cancels the fallback as soon as the monitor installs. Resigning the session cancels the fallback and pending checks. The native [Clipboard and Files](clipboard.md) host owns the captured payloads, OCR jobs and privacy checkpoint deadlines.

The native shell reads the existing history preference through the C ABI without opening a writable store. If the saved preference cannot be read, capture stays off. An earlier History-on measurement recorded 20.0 total process wake-ups per minute and 0.0 idle wake-ups per minute. The current host has not been measured.
