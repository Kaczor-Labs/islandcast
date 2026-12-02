# Native role tokens

The source generation is 2.1.1. To derive `tokens.json`, resolve the source's surface-1 and surface-2 references to their colour values, resolve the panel, keycap and base radii to points, and resolve the reveal duration to seconds. Project those values onto the island, launcher and Settings roles used here. Drop all other entries and all source names and metadata except the generation number. The SHA-256 in `tokens.sha256` pins the bytes of this audited subset.

The Xcode build checks the pin, compares the generated mapping byte for byte and checks Swift source for literal colours, radii and animation durations outside Design. The Island grow and shrink timings follow the Island feature contract.

When the approved generation changes, derive and audit the new subset, update its pin and run `python3 check-tokens.py --write-mapping` from this folder. Run `python3 test-check-tokens.py` to exercise the linter.
