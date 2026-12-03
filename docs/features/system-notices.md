# System notices

The resting pill warns when the startup disk runs low on free space or the battery runs low while the Mac runs on it. Each notice is one line with a symbol, in the pill's own dark tint. A click on the notice dismisses it. The Island settings page turns each notice on or off and sets its threshold.

Code: `crates/core/src/system_notices` (thresholds, hysteresis, dismissal), `crates/mac/src/system_notices` (battery and disk readings, power and wake events), `crates/ui/src/system_notices` (the pill's row and the Notices section), `crates/app/src/system_notices.rs` (wiring).

The native host also samples on volume mount, unmount and rename notifications. It passes power and disk readings to core and checks dismissed notices again on the next event. It owns no deadline.

## Invariants

- Idle CPU stays 0.0%. Readings arrive only on events: an IOKit power source notification (`IOPSNotificationCreateRunLoopSource`), the system waking (`NSWorkspaceDidWakeNotification`), app start and the launcher opening. Add no timer and no polling loop.
- Free space is read with `statvfs` on `/`, which needs no privacy permission. It counts the space available to the user and leaves out purgeable space, so it can read lower than Finder.
- The battery notice shows only while the Mac runs on its battery and is not charging. Plugging in clears it at once. A Mac with no battery never shows it.
- The disk notice shows when free space is below its floor (`<`) and clears once it reaches the floor plus 2 GB. The battery notice shows when the charge is at or below its threshold (`<=`) and clears once it reaches the threshold plus 5 points. A reading inside the margin keeps the notice as it was, so it does not flicker.
- A dismissed notice stays away for 4 hours while its condition holds, or until the condition clears; a later drop shows it again. The 4 hours are checked when the next reading arrives, not by a timer.
- Turning a notice off hides it at once. A changed threshold is applied to the last reading at once.
- The battery notice comes before the disk notice. A level being shown and an archive notice both come before either; a download comes after.
- The thresholds offered are 5 to 100 GB and 5% to 30%; stored values outside them are clamped. The defaults are on, 20 GB and 15%.
- Every rule above is tested in `crates/core/src/system_notices`.
