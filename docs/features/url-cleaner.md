# URL cleaner

`Clean URL` reads one address from the clipboard, removes its tracking parts and copies the clean address back. It is a Small Tools command: it shows in the launcher, takes an alias and a hot key in Settings → Small Tools, and stays off until the Small Tools switch is on.

The rules live in `crates/core/src/url_cleaner`. They are the one tracking rule set: Clean Copied Links, Copy Path and Shorten Link call the same code. `Operation::clean_url` in `crates/core/src/downloads_extras/small_tools.rs` runs the command, `crates/mac/src/downloads_extras/desktop.rs` reads and writes the clipboard, and the result shows in the island's notice.

## Invariants

- The rules are pure: no I/O, no clock, no state. The same input always gives the same output, and cleaning a cleaned address changes nothing.
- `clean` answers one of three ways: `Cleaned` with the new address, `AlreadyClean`, or `NotUrl`. Only a single `http` or `https` address with a host counts. Text with inner spaces, other schemes and bare domains are `NotUrl`. Surrounding whitespace is ignored.
- Tracking query keys are removed: every `utm_*` key and click or campaign ids such as `fbclid`, `gclid`, `dclid`, `msclkid`, `yclid`, `twclid`, `ttclid`, `igshid`, `igsh`, `mc_cid`, `mc_eid`, `_ga`, `_gl`, `_hsenc`, `ref_src`, `ref_url`, `spm`, `oly_*_id`, `rb_clickid`, `s_cid`, `wickedid`, `fb_action_*`, `fb_source` and `__twitter_impression`. Keys are compared after percent-decoding and lowercasing.
- Some keys go only on the sites where they mark a share: `si` on YouTube and Spotify, `feature`, `kw` and `pp` on YouTube, `s`, `t`, `cn`, `src` and `refsrc` on X and Twitter, and the share keys of Reddit, TikTok, Bilibili and Xiaohongshu. Elsewhere these keys may be real parameters and stay.
- Amazon means a store domain from a fixed list, such as `amazon.com`, `amazon.co.uk`, `amazon.de`, `amazon.pl` or `amazon.co.jp`, bare or behind `www.`, `m.`, `smile.`, `gp.` or `music.`. AWS, developer pages and other `amazon.*` hosts are left alone. On a store, path segments that start with `ref=` are dropped, along with the `ref`, `ref_`, `qid`, `sr`, `crid`, `sprefix`, `tag`, `linkCode`, `linkId`, `ascsubtag`, `content-id`, `_encoding`, `dib`, `dib_tag`, `pf_rd_*` and `pd_rd_*` keys. Search words and variant keys such as `k`, `keywords`, `th` and `psc` stay.
- Everything else is kept byte for byte: functional keys (`v`, `t`, `q`, `page`, …), their order, the port, the fragment and the original percent-encoding. A query left empty loses its `?`. Empty `&&` pairs are dropped only when something was removed.
- The command writes the clipboard only when the address changed. An already clean address says "URL Already Clean"; no address says "No link in the clipboard."
- Zero idle cost: the command runs only when chosen or its hot key is pressed. It adds no timer, no clipboard polling and no background thread.

## Cleaning on copy

Settings → Clipboard already has **Clean Copied Links** (the legacy app keeps it on Clipboard & Files), which rewrites a copied address while clipboard history records it. It rides the existing capture, so it adds no timer. `Clean URL` does not add a second switch for the same job.

`Clean URL` reads the same keep, extra and per-site fields, even while Clean Copied Links is off. A kept key stays, an extra or per-site key goes, and keeping `ref` also keeps Amazon's `/ref=` path segments. Because both use one rule set and cleaning is idempotent, the address `Clean URL` writes is already clean for Clean Copied Links, so the capture never rewrites it a second time.

## Left out

- An inline argument in the launcher. Built-in commands take no argument field, and a typed address does not match the command's row. Copy the address, then run `Clean URL`.

## Native host

The native Clean URL command checks the pasteboard version before writing. Clean Copied Links applies the core's copy rules on observed versions and preserves native URL flavors. Both native writes carry the internal history marker so the observer skips its own copy.
