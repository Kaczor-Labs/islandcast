# Placeholders

- Parse the template separately from supplied values. Insert clipboard, selection and arguments literally. Preserve unknown or malformed tokens.
- A token runs from `{` to the first `}`. A malformed one stays as text from its `{`, and parsing resumes after that brace, so a token inside it still expands. `cursor` and `snippet:` are lowercase only. Parameter keys are any text before `=`; an unknown key leaves the token literal. A bare value runs to the next `key=`.
- Capture the current clipboard and up to 20 newest plain-text entries from the active clipboard history, in history order. When history is off, only current plain text is available. Add current plain text at the front only when it differs from the first record. An absent history position expands to empty.
- Capture local time, calendar, locale and zone once. Apply date offsets in written order. A token can override the format or locale. Generate a fresh UUID for each occurrence.
- Share argument fields by exact name in first occurrence order. Quicklink blank fields use their occurrence defaults. An explicit empty snippet argument is a value.
- Resolve enabled snippet references by folded name first, then keyword, breaking ties by path. Keep cyclic, missing and over-depth references literal. Limit nesting to five beyond the root.
- Remove valid cursor tokens and use the first position in expanded graphemes. Apply modifiers left to right. Quicklinks also percent-encode substituted values unless the template is an absolute or tilde path, or the token already requested raw or explicit URL encoding.

- The quicklink and snippet editors insert tokens at the current edit position. Their activation surfaces ask for argument values before completing a transfer.

## Native host

The native host snapshots clipboard text, recent history and the local clock before prompting. Rust parses and expands the template. The host formats the date requests with the captured calendar and locale and applies the returned grapheme cursor in the destination editor.
