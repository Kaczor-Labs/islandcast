# AI Usage

The island's Agents page shows how much of each coding agent's subscription quota is left. Choose **AI Usage** in the launcher and the page replaces the launcher's list inside the open island. Escape puts it away.

Each configured account has a card. Pinned accounts come first, then the rest in the order they were added. With more than one account the cards sit in two columns, so six accounts fill a 2×3 grid. A card shows the account's name, provider and plan, and one row per quota window: what is left, a bar, when the window resets and its pace. Pace compares the share of the quota used with the share of the window's time gone. **On pace** means the quota lasts until the reset. **Out in 2h 10m** means it runs out before the reset at the rate so far. **Used up** means nothing is left.

Accounts are set in **Settings → AI Usage**. An account has a provider (Antigravity, Claude Code, Codex or Grok), a name, an optional binary and an optional profile folder. The binary is a name looked up in the search folders, or a path. A blank binary uses the provider's own name (`agy`, `claude`, `codex` or `grok`). Separate wrappers such as `claude.work` work as binaries. The profile folder is passed as `CLAUDE_CONFIG_DIR` for Claude Code and `CODEX_HOME` for Codex, so one binary can read several logged-in profiles. A leading `~/` is the home folder.

Code: `crates/core/src/ai_usage` (the CLI calls, the parsers, pace, the cache and the files), `crates/ui/src/ai_usage` (the page and its Settings page), `crates/app/src/ai_usage.rs` (the wiring).

The CLI calls and their parsers are ported from [rust-llm-quota](https://github.com/conao3/rust-llm-quota) (Apache-2.0). Each ported file names its source in its first lines.

| Provider | What Islandcast runs |
| --- | --- |
| Antigravity | `<bin> -p /usage`, reading its tab-separated rows |
| Claude Code | `<bin> --input-format stream-json --output-format stream-json --verbose --no-session-persistence --setting-sources ""`, sending the `initialize` and `get_usage` control requests |
| Codex | `<bin> app-server`, sending `initialize`, `initialized` and `account/rateLimits/read` |
| Grok | `<bin> agent stdio`, sending `initialize` and `_x.ai/billing` |

The native AI Usage page reads the existing accounts and cache on open and displays the cache immediately. The core returns the accounts due for a check. The host submits them through an injected fetch interface only while the page is visible. A fake drives the refresh tests. The native app uses cached data until a tools worker implements the fetch interface.

## Invariants

- Idle CPU stays at 0.0% ([Island](island.md)). Nothing runs on a timer and nothing polls. Opening the page draws the cached values at once and re-reads only the accounts not checked in the last 60 seconds. **Refresh** re-reads every account. A countdown is computed when the page draws and does not tick.
- Each read runs the CLI once, in a process group of its own, on a thread of its own. The whole group is killed when the answer arrives or after 30 seconds, including a CLI that closed its output but kept running, so a wrapper script leaves nothing behind. No async runtime is used.
- A failed read keeps the account's last report on its card and shows why the read failed. A missing binary, a CLI that fails, an answer that is not a quota and a timeout are each reported this way.
- `core` holds every rule that can be tested without a screen and builds and tests on Linux.
- The account list and the cache are JSON files in Islandcast's data folder. A save writes a new file and renames it over the old one. An account list that cannot be read is renamed to `ai-usage-accounts.json.invalid`, so nothing overwrites it, and the Settings page says so. A cache that cannot be read is treated as empty.
- The app ships with no accounts. Nothing names a person or an account.
- The CLI runs with a `PATH` of its own folder, then `PATH`, then `~/.local/bin`, `~/.bun/bin`, `~/.npm-global/bin`, `/opt/homebrew/bin` and `/usr/local/bin`, so a CLI that is a script finds its interpreter when Islandcast starts from the Dock.

## Files

`ai-usage-accounts.json`:

```json
{
  "accounts": [
    {
      "id": "4b0c3c5e-0d8c-4c43-9d55-2f3b9b9b6a10",
      "provider": "claude",
      "label": "Work",
      "binary": null,
      "profile": "~/.claude-work",
      "pinned": true
    }
  ]
}
```

`provider` is `antigravity`, `claude`, `codex` or `grok`. `binary`, `profile` and `pinned` may be left out.

`ai-usage-cache.json` maps each account's `id` to its last check: `checked_at` and the last `error` (Unix seconds and text), and the last successful `report` with its `plan`, `observed_at` and `windows`. A window has `period_type`, `label`, `used_percent`, `remaining_percent`, and `starts_at`, `resets_at` (Unix seconds) and `minutes` where known.

## Platform coverage

The parsers, pace, the cache, the files and the CLI runner are tested in `core` on Linux, the runner against small shell scripts that answer, fail, stay silent or are missing. The views are tested in headless windows. Reading real CLIs needs live verification on a Mac with each CLI logged in.

Run `cargo run -p islandcast --example shots -- <folder> --ai-usage` to render the page and its Settings page with sample accounts.
