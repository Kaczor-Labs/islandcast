# System Monitor

An on-demand System page inside the open island. It shows CPU load, memory used of total, the startup disk's free and used space, network download and upload rates, the five busiest processes with their memory footprint, and ejectable disks with an Eject button. The page header carries a one-line summary (the Home line). The feature is off until the System Monitor switch on Settings › Island turns it on. While it is on, the launcher lists System Monitor.

When CPU, memory pressure or the startup disk crosses its warning line, the page says so in words beside the value, and the resting pill shows the resource's glyph and one word in warning ink: Hot (CPU), Memory or Disk. The pill shows the state of the last read taken while the page was open; it never reads the system while the island is closed. The pill gives way to every other activity; see the [pill order](island.md#invariants).

The launcher's Eject All Disks system action ejects every disk the page lists, with the same rule.

Code: `crates/core/src/system_monitor` (rates, warning lines, process ranking, which volumes eject, eject state, labels and units), `crates/mac/src/system_monitor.rs` (the reads and one-volume eject), `crates/ui/src/system_monitor` (the page and the pill's warning), `crates/app/src/system_monitor.rs` (the command, the page's life and the switch).

The native host schedules one visible read at a time, starting with a baseline, then a 0.5-second wake and 2-second wakes. It cancels the next wake and resets the core baseline at the start of closing. A read that was already running cannot update the page or pill after close.

## Invariants

- Idle CPU stays 0.0%. Nothing reads the system while the switch is off, while the island is closed or while the page is not on screen. There is no background timer.
- The page owns one task that reads: a baseline when the page opens, a second read 0.5 s later, then one every 2 s. `SystemPage::stop`, putting the page away, Escape, Back, the island starting to close and the switch turning off each drop that task at once. A read already under way finishes on its thread and its result is discarded. Before each read the task checks that the page is still alive.
- The launcher owns the page; the app keeps only a weak handle, so a page that leaves the launcher takes its reads with it. Reopening the island starts from the launcher, not the page.
- After a stop the next read is a new baseline: no rate, process CPU or CPU hold spans a gap.
- A CPU or network read the kernel refuses is `None`, never zeros: the last good read stays the baseline, so a failure never shows as a burst.
- A fresh page always tells the pill its warning on its first read, so a warning kept from an earlier page clears once the resource has cooled.
- CPU turns hot after 12 s without a break at or above 90% and cools below 75%. Memory turns hot at critical pressure and cools at normal; warning pressure keeps the current state. A startup disk of 10 GB or more is almost full under 10% free and under 20 GB free, and cools at 12% free or 24 GB free.
- A warning is never colour alone: "Running hot", "Pressure critical", "Almost full" on the page, a glyph and a word on the pill. The pill picks memory, then CPU, then the disk.
- CPU tick counters are 32-bit and wrap; deltas use wrapping subtraction. A network counter that goes back reads as an interface reset, 0 bytes per second, never a burst.
- Processes rank by CPU since the last read, then footprint, then name, then pid. A process with no earlier read, or whose CPU time went back because its pid was reused, has no CPU yet. Only processes the user may read are listed.
- A volume ejects when it is local, not internal, not the root file system, and ejectable or external. Eject All Disks uses the same rule (`VolumeFlags::is_ejectable`).
- One eject per volume runs at a time. A failed eject reads "In use by <app>" when a process holds a file on the volume, or "In use". A result that arrives after the page stopped is dropped.
- Units: memory in binary units as Activity Monitor shows it, disk space in decimal units as Finder shows it, rates in decimal bytes per second.
- Reads use public kernel interfaces with no privacy permission: `host_statistics` CPU ticks, `host_statistics64` with `kern.memorystatus_vm_pressure_level`, `statfs` on `/`, `NET_RT_IFLIST2` 64-bit interface counters, `proc_pid_rusage` and `proc_listpidspath` from libproc, and `NSWorkspace` to eject.
