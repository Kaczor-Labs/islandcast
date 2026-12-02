# Native role tokens

`tokens.json` pins the audited, resolved role values from generation 2.1.1. Surface values resolve from surface-1 and surface-2. Corner values resolve from the panel, keycap and base radius tokens. The Settings fade uses the reveal duration. The projection lists only the roles drawn by the native UI.

The Xcode build checks the SHA-256, compares the generated mapping byte for byte and checks Swift source for literal colours, radii and animation durations outside Design. The Island grow and shrink timings follow the Island feature contract.

When an approved generation changes, regenerate the mapping with `python3 check-tokens.py --write-mapping` from this folder after updating the pin. Audit the exported file before committing it.
