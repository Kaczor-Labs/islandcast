# Script Commands

Executable files in one folder become launcher commands. Islandcast reads the same comment header as Raycast's Script Commands, so an existing Raycast script works unchanged. This is separate from the custom commands on the Script Commands Settings page, which are saved shell lines.

## Folder

- The folder is `~/.config/islandcast/commands/` until the General page's Script Folder section chooses another. The choice is one path in `script-commands-folder` in the app's data folder, saved as plain text, so a save never sets a damaged copy aside.
- The folder is read only when the launcher opens and when Reload is pressed. Nothing watches it and no timer reads it, so idle cost stays at zero.
- Only the top level is read, at most 512 files. Hidden files, folders, FIFOs and devices are ignored. A linked script counts.
- A file without an execute bit is skipped, and so is a file whose header is invalid. The folder row counts both.
- Only the first 64 KB of a file is read for its header. Commands are listed by title, caseless, then by path.

## Header

- A header line is a comment (`#`, `//` or `--`) holding `@raycast.<key> <value>` or `@islandcast.<key> <value>`. An `@islandcast` key wins over the same `@raycast` key. The first line for a key wins.
- `title` and `mode` are required. `schemaVersion`, when present, must be `1`.
- `mode` is `silent`, `compact`, `fullOutput` or `islandCard`. Raycast's `inline` runs once, like `compact`, because Islandcast never re-runs a script on a timer.
- `description` and `packageName` are search words. `packageName` is the row's subtitle.
- `icon` is used when it is an SF Symbol name. An emoji, file or URL icon falls back to the terminal symbol.
- `argument1` to `argument3` are JSON objects with `type` (`text`, `password` or `dropdown`), `placeholder`, `optional`, `percentEncoded` and, for a dropdown, `data`. A number cannot be skipped. A dropdown needs at least one value.
- A `password` field is not masked yet; it reads like a text field.

## Running

- The legacy launcher shows arguments inline on the selected row. The native launcher uses its existing argument form. An empty required field blocks the run.
- The script runs as itself with `Command::new`. Each value is its own argument and no shell reads it. An empty optional value is passed as an empty string, so later positions stay put. A `percentEncoded` value is encoded like `encodeURIComponent`. A dropdown value must be one of its listed values.
- The working folder is the script's folder. The environment is Islandcast's, plus `ISLANDCAST=1`. Standard input is empty.
- The host scans the folder and builds the argument vector with the core parser. It sends that plan to a `tools` worker. The worker checks the current executable header and argument count before starting the script.
- The script runs in its own process group. Cancel or loss of the host kills the group. After 15 seconds the worker sends SIGTERM and allows up to 2 more seconds before SIGKILL. The worker reaps the script before returning.
- The first 256 KB of stdout and of stderr are kept. Core can retain bounded chunks for each stream and report whether either stream was cut. The worker keeps reading both pipes to the end, so a chatty script never blocks on a full pipe.
- Runs happen off the main thread and wait on the process and its pipes, never on a polling loop. The worker saves the raw streams in the host's attempt directory and returns exit metadata through the [worker protocol](workers.md#script-commands-and-ai-usage).

## Output

- `silent` closes the launcher and shows the last output line on the island, if there is one.
- `compact` closes the launcher and shows the last output line on the island.
- `fullOutput` keeps the launcher open on a scrollable page with stdout, then stderr. The page says when output was cut. Escape or Back closes it.
- `islandCard` closes the launcher and shows the card the script prints as one JSON object: `title` (required), `subtitle`, `progress` (clamped to `0..=1`), `badge`, `tone` (`neutral`, `info`, `success`, `warning`, `danger`), `detail` and `action` or `actions` (`{ "title", "url" }`). Output that is not such an object becomes a text card: the first line is the title, the rest is the detail.
- Only an `http` or `https` link without credentials becomes the card's action. Any other link is dropped.
- A failed run shows a danger card with the last error line and the exit status. A `fullOutput` run adds the status at the end of its page.
- Card text is limited: title 80 characters, subtitle 120, badge 16, detail 2,000. Terminal escape codes are removed.
- A card widens the pill to fit. The legacy pill limits its width to 460 points. A level being shown, an archive notice and the system and Bluetooth notices take precedence over it; it takes precedence over the countdown, the push badge and a download. See the [pill order](island.md#invariants).
- A card stays 6 seconds, with one timer that a newer card replaces. A click opens its link, or else its detail as a page, and takes it down.

## Native host

The native launcher scans on a background executor when it opens and lists matching scripts with the other commands. It uses the core catalogue to prepare and validate their arguments. The host creates a fresh attempt directory for each run and sends the plan to a Tools worker. It reads the capped streams after Done and a successful worker exit, removes the attempt directory and asks core to format the output for the selected mode.

The native launcher shows full output in its scrollable page. Back or Escape cancels a run on that page. Other modes close the launcher and use the pill's existing activity display. Clicking the activity opens the action or detail when present. Headless tests run fixture scripts through the native host and cover the stream caps, output formatting, cancellation, reaping and attempt cleanup.
