# Alarms

Alarms that ring on the island. Set one from the launcher, see the ringing alarm on the resting pill, and snooze, dismiss, switch off or delete alarms on the Alarms page.

Code: `crates/core/src/alarm` (what a typed alarm means, when each alarm rings next, Snooze and Dismiss, the alarms file), `crates/ui/src/alarm` (the Alarms page and the pill's ringing alarm), `crates/mac/src/alarm.rs` (the wall clock and the ring sound), `crates/app/src/alarm.rs` (the wiring). The switches sit on the Island settings page.

The native host passes wall time and the current time zone to core and keeps one cancelable wake for the returned deadline. AppKit wake events recheck overdue alarms. The native page keeps the existing alarms file and plays the Glass sound only when core reports a new ring.

## Use

- Type `Alarm 07:30 standup`, `Alarm 7:30am`, `Alarm 15:00` or `Alarm 6:45 weekdays gym` in the launcher and press Return.
- Run `Alarms` to open the Alarms page. Each alarm has a switch and a Delete button. Escape or Back closes the page.
- While an alarm rings, the pill shows `Alarm 07:30`. Click it to open the Alarms page, then choose Snooze 5 min or Dismiss.

## Invariants

- Idle CPU stays 0.0%. At most one wake is pending: the earliest deadline of an enabled alarm. With no alarm armed, with only a one-off alarm ringing, or with the switch off, nothing is scheduled. Every change replaces the pending wake.
- The rules in core read no clock. They take a `Clock` that gives the Unix time and the local offset at a moment, so tests run on fixed times. Local times turn into UTC with the offset in force at that moment, so a daylight-saving change before the alarm moves it with the wall clock. When the clock skips the alarm's time, the alarm moves forward by the size of the jump.
- A wake is a delay that stops while the Mac sleeps. An alarm whose time passed during sleep rings when the wake fires after waking. A change of the system clock or time zone takes effect at the next change to the alarms.
- A typed alarm is the word `alarm`, then a time, then optional repeat words, then an optional label. A time is `H:MM` or `HH:MM` on the 24-hour clock, or `H`, `H:MM` with `am` or `pm`, joined or apart. Repeat words are `daily`, `every day`, `weekdays`, `weekends` and day names such as `mon`, `wednesday` or `mon,wed,fri`. The label is cut to 40 characters. A time that cannot be read shows why on the launcher row.
- The list holds at most 32 alarms. A full list shows why on the launcher row, and choosing the row opens the Alarms page.
- An alarm rings once at its time. A one-off alarm stays ringing until Snooze or Dismiss; Dismiss turns it off. A repeating alarm keeps its next day while it rings. Snooze rings it again 5 minutes later. When several are due at once the earliest rings and the others count as dismissed.
- Ringing and snoozes live in memory. A restart arms every enabled alarm for its next time after the start.
- The ring plays the system's Glass sound once, unless Play a sound is off.
- The pill shows one thing at a time. A ringing alarm comes right after a level being shown and before everything else. See the [pill order](island.md#invariants). A click goes to what the pill shows.
- The file `alarms.json` in the data folder holds both switches and the list. It is replaced in one step through a temporary file. Each alarm is read on its own: an impossible time or a repeated id is dropped, and the list is cut to 32.
- The Island Alarms switch on the Island settings page starts on. Turning it off dismisses a ringing alarm, closes the Alarms page and takes the alarms' launcher rows away. Turning it back on skips the times that passed while it was off.
