# AI Usage

The island's Agents page shows how much of each coding agent's subscription quota is left. Choose **AI Usage** in the launcher and the page replaces the launcher's list inside the open island. Escape puts it away.

Each configured account has a card. Pinned accounts come first, then the rest in the order they were added. With more than one account the cards sit in two columns, so six accounts fill a 2×3 grid. A card shows the account's name, provider and plan, and one row per quota window: what is left, a bar, when the window resets and its pace. Pace compares the share of the quota used with the share of the window's time gone. **On pace** means the quota lasts until the reset. **Out in 2h 10m** means it runs out before the reset at the rate so far. **Used up** means nothing is left.

Accounts are set in **Settings → AI Usage**. An account has a provider (Antigravity, Claude Code, Codex or Grok), a name, an optional binary and an optional profile folder. The binary is a name looked up in the search folders, or a path. A blank binary uses the provider's own name (`agy`, `claude`, `codex` or `grok`). Separate wrappers such as `claude.work` work as binaries. The profile folder is passed as `CLAUDE_CONFIG_DIR` for Claude Code and `CODEX_HOME` for Codex, so one binary can read several logged-in profiles. A leading `~/` is the home folder.

Code: `crates/core/src/ai_usage` holds the CLI calls, parsers, pace, cache and files. The [Tools job](workers.md#script-commands-and-ai-usage) fetches one account when called. The legacy page and wiring are in `crates/ui/src/ai_usage` and `crates/app/src/ai_usage.rs`.

The CLI calls and their parsers are ported from [rust-llm-quota](https://github.com/conao3/rust-llm-quota) (Apache-2.0). Each ported file names its source in its first lines.

| Provider | What Islandcast runs |
| --- | --- |
| Antigravity | `<bin> -p /usage`, reading its tab-separated rows |
| Claude Code | `<bin> --input-format stream-json --output-format stream-json --verbose --no-session-persistence --setting-sources ""`, sending the `initialize` and `get_usage` control requests |
| Codex | `<bin> app-server`, sending `initialize`, `initialized` and `account/rateLimits/read` |
| Grok | `<bin> agent stdio`, sending `initialize` and `_x.ai/billing` |

The native AI Usage page loads accounts and the cache through core when it opens. The page shows the cache immediately. Core returns the account configurations due for a check and the host submits one Tools job per account. The host writes successful reports and failures through core's cache path. Closing the page cancels the active check and drops the remaining checks.

## Invariants

- Idle CPU stays at 0.0% ([Island](island.md)). Opening the page shows the cache at once and fetches only accounts whose last check was at least 60 seconds ago or that have no check yet. **Refresh** checks every account, even when a check is still fresh. The host starts jobs only while the page is visible. A countdown is computed when the page draws and does not tick.
- Each read runs the CLI once in its own process group. The worker waits on process exit, pipe readiness and one 30-second deadline. It kills the group and reaps the CLI after an answer, cancellation or timeout. The deadline also covers a CLI that closes stdout and keeps running.
- A read retains up to 1 MiB of stdout and 16 KiB of stderr. The line-based providers must return a matching response within the stdout limit. Antigravity drains its pipes while keeping the capped prefix.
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

The parsers, pace, cache, files and CLI runner are tested in `core` on Linux. Worker process tests use fake CLIs to verify the protocol, output caps and timeout. The native host tests check visibility, the freshness boundary and forced refresh with a fake clock and a fake CLI in a headless Tools worker. Reading real CLIs needs live verification on a Mac with each CLI logged in.

Run `cargo run -p islandcast --example shots -- <folder> --ai-usage` to render the page and its Settings page with sample accounts.
