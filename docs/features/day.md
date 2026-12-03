# Day

An optional launcher page with the weather where the user is, a few market quotes and the rest of today's events. It is off by default. Settings › Island › Day turns it on, takes a city and up to eight symbols, and asks for Calendar access. Once it is on, the launcher lists a Day command that opens the page. Escape or the back button closes it, and the Refresh button or ⌘R reloads it.

Code: `crates/core/src/day` (the feeds' URLs and replies, the agenda and when to refresh), `crates/ui/src/day` (the page), `crates/ui/src/settings/island.rs` (its Settings section), `crates/mac/src/day.rs` (HTTPS and EventKit), `crates/app/src/day.rs` (the wiring).

The native host checks EventKit access and reads events off the main actor. It opens the event store only with full access. Day shows the permission state alongside the feeds, and the explicit Settings action is the only path that can request access. The host holds one minute wake while the page is visible and cancels it when navigation closes the page. Closing or disabling the page cancels its calendar and feed work. A cancelled refresh preserves the last completed feed check. Core applies feed results against the current city and symbols.

## Feeds

- Weather comes from Open-Meteo, which needs no key: the city search on `geocoding-api.open-meteo.com` and the forecast on `api.open-meteo.com`. The page shows the current conditions and the next five hours, in Fahrenheit when Language & Region says so.
- Quotes come from Yahoo Finance's chart endpoint on `query1.finance.yahoo.com`, which needs no key: price and change since the previous close.
- Events come from EventKit: today's events that have not ended, all-day ones first, at most five rows and a `+N more` line.

## Invariants

- Idle CPU stays 0.0%. Nothing runs while the page is off or out of sight. The minute tick exists only while the page is the launcher's screen and the launcher is open. It is dropped when another screen replaces the page, when Escape or Back closes it, when the launcher is put away and when the page is switched off.
- A refresh is due only while the page is visible: weather every 30 minutes, quotes every 5 minutes, a failed one again after a minute, and either at once when the clock went back. One request per feed runs at a time. An answer for a city or a list of symbols that has since changed is dropped.
- Values that are past their interval by more than a minute, or whose last refresh failed, carry a Not current badge.
- Every request goes through `/usr/bin/curl` with `--disable`, `--proto =https`, `--noproxy *`, a 20-second limit and a 512 KB limit, and without following redirects. Before curl runs, the address must be HTTPS on the default port of one of the three hosts above, with no user name. Nothing is cached and no cookies are kept.
- Calendar access is only read, never asked for, except when the user clicks Grant Access… in Settings. No start, background work, page or test asks. When macOS has already refused, the button opens the Calendars privacy pane instead.
- A city is saved only once Open-Meteo has found it. A city it does not know shows an error under the field and keeps the saved one.
- The settings live in `day.json` beside the launcher's settings. A value that cannot be read costs only itself. Backups do not include it yet.
