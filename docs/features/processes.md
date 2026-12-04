# Kill Process

Kill Process in the launcher lists running applications first, then the user's other processes. Type to filter, pick one, and Return ends it at once.

Code: `crates/core/src/processes` (the rules), `crates/mac/src/processes` (snapshot and signal), `crates/ui/src/processes` (the page), `crates/app/src/processes.rs` (wiring).

## Invariants

- The command is Islandcast's own; it has no Tinycast source. Its entry is `command:kill-process`, named Kill Process and also found by "kill a process", "force quit", "terminate", "end task" and "pid".
- Applications are the workspace's running applications with a Dock icon. The rest are every other process the current user owns, read with `proc_listallpids` and `proc_pidinfo`. A process found in both lists appears once, as the application.
- Applications come first, then background processes, each sorted by name without regard to case, then by pid. A query keeps that grouping and ranks each group by the launcher's fuzzy matcher. A query of digits also finds the pids it starts.
- Return sends `SIGTERM`. Command–Return, the Force Kill button, sends `SIGKILL`. A double-click sends `SIGTERM`. Return acts once per press: a held key's repeats end nothing until it is let go or the window loses focus.
- `Target` refuses pid 1 and below (0 and negative ids signal process groups, and 1 is `launchd`) and Islandcast's own pid. The list leaves those out too. A process another user owns is never listed, and macOS refuses to signal it anyway; the page shows that refusal.
- After a signal the list is read again and the ended pid is left out. A process that ignores `SIGTERM` comes back on the next refresh. A process that already ended counts as ended. Each row keeps its process's start time and short name from `proc_pidinfo`; before a signal they are read again, and a pid that now belongs to another process is not signalled: the page reads the list again and says the process already ended.
- Idle CPU stays at 0.0% ([Island](island.md)). Processes are read only when the page opens, after a signal and on Command–R. Nothing polls, observes or keeps a timer. CPU use is not shown, because a percentage needs two readings over time.
- Escape clears the query first, then goes back to root search. Command–W closes the launcher as on every screen.
- Rows show the app's own icon from `NSWorkspace` or a grey gear tile, the bundle id or executable path, resident memory and the pid.

## Native host

The native process adapter assigns a generation to each on-demand snapshot. It accepts a signal only for a row from the current generation with a readable identity, then compares it to the process still at that PID. Closing the page invalidates the remembered rows. The host returns a refused signal to its caller and schedules no sampling.

The former legacy fallback that signalled a PID without a readable identity is left out. A row without an identity remains visible but cannot receive a signal.
