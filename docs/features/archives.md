# Archives

In Settings, open Clipboard & Files and turn on Archives. The five commands appear in the launcher. Each command has an alias, a global hotkey and a checkbox for launcher visibility. Turning Archives off pauses extraction, stops compression and gives its default file associations back to Archive Utility when available.

## Invariants

- **Input.** Extract Archive opens the system file picker and accepts multiple archives. Finder opens join the same queue. Compression reads Finder's selection and accepts files, folders and symbolic links from one parent directory.
- **Formats.** ZIP uses ditto with resource forks and preserved links. 7z uses 7zz or 7z. Tar.zst uses bsdtar with zstd. Extraction follows the filename route, including split volumes, older Mac archives, and single compressed files. Install commands appear when an optional tool is missing.
- **Placement.** Results land beside the input. Compression uses the whole single input name or the parent directory's name for a selection. Extraction uses a single contained item's name or puts several items in a folder named after the archive. A conflict adds a number before the extension, starting at 2. A dangling symbolic link also reserves its name. Publication uses exclusive rename and falls back to the system move operation on volumes that do not support it.
- **Validation.** The worker reads the archive listing before extracting. It refuses absolute paths, parent traversal, drive prefixes, folded name collisions, writes through links, unsafe hard-link targets and excessive expansion. Single-stream decompression is capped in the child process. Archive bytes stream through the tools.
- **Cancellation and recovery.** Compression writes in a private same-volume directory and removes partial output. A single extraction and a single compression can run together. Extraction keeps a queue journal and stages each result separately. A kept archive remains unchanged on cancellation. In-place extraction can keep files that HatchZip already wrote. Protected checkpoints can resume only from a matching journal entry beside the same archive.
- **Passwords.** HatchZip can prompt up to three times per job. Each answer stays in memory for that job and goes to the child in its environment. The password prompt pauses clipboard capture and submitting purges matching saved clipboard entries. Protected 7z and RAR archives stay intact. A protected ZIP can extract in place.
- **Feedback.** The island shows progress, failure and completion. Click a running archive operation to ask to stop it, or a result to reveal its file in Finder.

Core owns routing, validation, staging and publication. Mac owns Finder, Launch Services and native file operations. The app owns the queue and settings, and the UI draws the settings section, questions and island activity.
