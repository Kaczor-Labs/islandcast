# Clipboard History observation

The native monitor checks the pasteboard after key and mouse release, foreground application changes, launcher opening, and session or system wake. A key, click or activation schedules one check to allow the originating app to finish its copy. Enabling capture or returning to the active session establishes a fresh baseline. An inactive session removes the monitors and cancels pending capture checks.

macOS supplies no general pasteboard notification. A copy made by a script or Universal Clipboard while the system is quiet is observed at the next input, activation or launcher event. A later copy can replace that version first. Global keyboard events are available only with an existing grant. The launcher can still read the latest version when the grant is absent.

The native monitor schedules no repeating capture timer. This differs from the active-session fallback in parity row 7. The legacy monitor retains its polling behavior. The native [Clipboard and Files](clipboard.md) host owns the captured payloads, OCR jobs and privacy checkpoint deadlines.
