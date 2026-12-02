# URL cleaner

`Clean URL` reads one address from the clipboard, removes its tracking parts and copies the clean address back. It is a Small Tools command: it shows in the launcher, takes an alias and a hot key in Settings → Small Tools, and stays off until the Small Tools switch is on.

The rules live in `crates/core/src/url_cleaner`. `crates/app/src/downloads_extras/tools.rs` runs the command, `crates/mac/src/downloads_extras/desktop.rs` reads and writes the clipboard, and the result shows in the island's notice.

## Invariants

- The rules are pure: no I/O, no clock, no state. The same input always gives the same output, and cleaning a cleaned address changes nothing.
- `clean` answers one of three ways: `Cleaned` with the new address, `AlreadyClean`, or `NotUrl`. Only a single `http` or `https` address with a host counts. Text with inner spaces, other schemes and bare domains are `NotUrl`. Surrounding whitespace is ignored.
- Tracking query keys are removed: every `utm_*` key and click or campaign ids such as `fbclid`, `gclid`, `dclid`, `msclkid`, `yclid`, `twclid`, `ttclid`, `igshid`, `igsh`, `mc_cid`, `mc_eid`, `_ga`, `_gl`, `_hsenc`, `ref_src`, `ref_url` and `spm`. Keys are compared after percent-decoding and lowercasing.
- `si` is removed only on YouTube and Spotify, where it marks a share. YouTube also loses `feature` and `pp`. Elsewhere `si` may be a real parameter and stays.
- On Amazon (`amazon.` followed by a country ending), path segments that start with `ref=` are dropped, along with the `ref`, `ref_`, `qid`, `sr`, `crid`, `sprefix`, `tag`, `linkCode`, `linkId`, `ascsubtag`, `pf_rd_*` and `pd_rd_*` keys. Search words and variant keys such as `k`, `keywords`, `th` and `psc` stay.
- Everything else is kept byte for byte: functional keys (`v`, `t`, `q`, `page`, …), their order, the port, the fragment and the original percent-encoding. A query left empty loses its `?`. Empty `&&` pairs are dropped only when something was removed.
- The command writes the clipboard only when the address changed. An already clean address says "URL Already Clean"; no address says "No link in the clipboard."
- Zero idle cost: the command runs only when chosen or its hot key is pressed. It adds no timer, no clipboard polling and no background thread.

## Cleaning on copy

Settings → Clipboard & Files already has **Clean Copied Links**, which rewrites a copied address while clipboard history records it, with its own keep, extra and per-site rules. It rides the existing capture, so it adds no timer. `Clean URL` does not add a second switch for the same job.

## Left out

- An inline argument in the launcher. Built-in commands take no argument field, and a typed address does not match the command's row. Copy the address, then run `Clean URL`.
