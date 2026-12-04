# Motion & surface contract

Rules checked alongside code and 2x offscreen captures. Read before changing animations, panel transitions, or glass surfaces.

1. **Frequency-tier gate**
   - High-frequency (>10x/day: typing, arrow selection, hover, toggle): instant or quick ease-out, zero bounce.
   - Moderate (launcher open/close, page switch): retargetable transition using the pinned grow/shrink tokens in `native/Islandcast/Design/`.
   - Rare (confirmation/alert, highlight hold): deliberate ease-out; never block input or hold keyboard focus longer than needed.

2. **Zero launcher row stagger**
   - All visible launcher, clipboard, and page rows render in a single frame with zero per-row delay or index cascade.

3. **Dynamic Island exit-before-enter**
   - Unmount or collapse expanded body views cleanly before shrinking the panel outline back to the resting pill.
   - Reverse cleanly from the live interpolated frame if reopened mid-flight instead of queueing timed hide callbacks.

4. **macOS 14 solid fallback as baseline contrast contract**
   - Design and verify >=4.5:1 foreground contrast on the opaque Reduce Transparency / macOS 14–25 solid surface (`RoleTokens.*Surface`) first.
   - macOS 26 liquid glass layers over that contrast contract and never carries text legibility alone.

5. **Instant Reduce Motion**
   - When `accessibilityReduceMotion` is enabled (or Show animations is off), duration is `0`: snap frames, swap views directly, omit springs and animated blur.

6. **Zero idle wake-ups**
   - Drive panel frame interpolation with a display link only while moving, then cancel callbacks immediately on settle (`idle CPU = 0.0%`).
