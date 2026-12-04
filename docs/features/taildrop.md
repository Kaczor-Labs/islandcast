# Taildrop

Taildrop sends the current Finder selection to another device using its local Tailscale client. The switch is off by default in Settings › Clipboard & Files. The device list stays in memory. Aliases, shortcuts and whether to list each command are saved by its name-derived command ID.

## Invariants

- Enabling Taildrop and opening the launcher refresh the eligible devices through `tailscale file cp --targets`. The first device for each command ID wins. An unchanged list leaves the launcher alone.
- A missing CLI leaves no Taildrop command. An installed CLI that cannot return eligible devices leaves one Taildrop command which retries and shows the reason. `tailscale status --json` explains an unsuccessful listing through its `BackendState`.
- The bundled Tailscale CLI wins over the Homebrew paths. The bundled executable must pass its publisher requirement before listing and again before sending. An untrusted bundle blocks the command.
- Running a device command refreshes its eligibility and sends only if the refreshed device with that command ID still has the chosen device's address; another device that shares the name-derived ID gets nothing. It then reads the current Finder selection through Apple Events. Offline devices and refused Finder Automation get their own results. Existing local files travel in Finder order. Folders and app bundles travel as individually named zip files made with `ditto`.
- Every tool receives an argument list. Only a literal IP address from the device listing gets the destination colon. No remote file URL is accepted. One operation runs at a time and cancels the current tool when the progress notice is clicked. The selection and tools run off the UI thread. The worker waits for pipe data, child exit and cancellation events. It keeps bounded tool output and stops the tool group when cancelled.
- The same island notice, under the open launcher, else the Settings window, else the island, shows activity until the item count is known, the fraction of items sent for a multi-item selection, and the result. Turning the switch off cancels quietly, clears the notice and removes the commands and hotkeys. Transfer errors refresh the devices. Scratch files are removed on every exit.

Receiving, auto-accept and the separate AirDrop command are outside this feature.

The [Tools worker](workers.md) refreshes and verifies the target before asking the app for the Finder selection. It sends with the existing Taildrop plan and returns the item count. Cancel wakes the active child, and the supervisor terminates any remaining process group members.
