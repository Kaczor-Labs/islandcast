# Timer

A countdown that lives on the island. Start it from the launcher, watch it on the resting pill, and control it from the Timer page.

Code: `crates/core/src/timer` (what a typed timer means and how the countdown moves), `crates/ui/src/timer` (the Timer page and the pill's countdown), `crates/mac/src/timer.rs` (the clock and the finish sound), `crates/app/src/timer.rs` (the wiring). The switch and the launcher commands sit with the other Small Tools commands in `crates/core/src/downloads_extras/commands.rs`.

The native host uses a sleep-inclusive monotonic clock and one cancelable wake. The returned delay follows the displayed second while the countdown or Timer page is visible and the finish deadline otherwise. The host also checks the countdown on an AppKit wake event.

## Use

- Type `Timer 5m`, `Timer 25m focus`, `Timer 1h30m` or `Timer 90s` in the launcher and press Return.
- Run a preset: `Timer 5m`, `Timer 10m`, `Timer 15m`, `Timer 25m`. Run `Timer` to open the Timer page.
- Control a countdown with `Pause / Resume Timer`, `Add 1 Minute` and `Stop Timer`, or with the page's buttons: Pause or Resume, `+1m`, Reset, Stop.
- Click the countdown on the pill to open the Timer page. Escape or Back closes the page.

## Invariants

- Idle CPU stays 0.0%. With no countdown, a paused countdown or a finished one, nothing is scheduled. A running countdown has at most one pending wake: the next change of the shown second while the pill or the Timer page shows it, otherwise its finish. A notice or script card that covers the countdown on the pill counts as not shown, so the countdown sleeps until its finish until the cover goes. Pause, Stop, finishing and turning the switch off drop that wake at once.
- The rules in core take the current time as a `Duration` and never read a clock. A paused countdown keeps the exact time left, so pause and resume never drift.
- The clock is `CLOCK_MONOTONIC`, which keeps counting while the Mac sleeps. A wake is a delay that stops during sleep, so a countdown that ends during sleep finishes within a second of waking while the pill shows it, and at its delayed wake while nothing shows it.
- A typed timer is the word `timer`, then duration words, then an optional label. Duration words are `1h30m`, `25min`, `90s`, `2 min`, or a bare number of minutes. The words after them are the label, cut to 40 characters. A timer runs from 1 second to 24 hours; anything else shows why on the launcher row.
- The pill shows `mm:ss`, or `hh:mm:ss` from an hour up, in whole seconds rounded up. A paused countdown is dimmed. A finished one shows `Timer Done` or `Done · <label>` until it is clicked, stopped or replaced, and plays the system's Glass sound once.
- The pill shows one thing at a time. The countdown follows the notices and a script card and comes before the push badge and a download. See the [pill order](island.md#invariants). A click goes to what the pill shows.
- The Island Timer switch on the Small Tools page starts on. Turning it off stops the countdown and takes its rows out of the launcher.
