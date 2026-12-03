# Bluetooth accessories

The island tells you when a connected Bluetooth accessory runs low, and the launcher switches your headphones' noise control mode.

In Settings, open Island. Under Island Notices, **Low Bluetooth battery** turns the notice on or off, and **Notify at** picks the threshold: 10, 15, 20, 25 or 30 percent. Both start at on and 20 percent.

The launcher lists four commands: **Noise Control: Active Noise Cancellation**, **Noise Control: Transparency**, **Noise Control: Adaptive** and **Noise Control: Off**. Each switches the first connected headphones that report a listening mode, then the island confirms the mode.

## Invariants

- **No polling.** Levels are read when an accessory connects or disconnects, when the launcher opens, and once when a dismissed notice may come back. There is no repeating timer.
- **Threshold.** A notice shows when an accessory's lowest level is at or under the threshold. The lowest level is the device's own or either earbud's. The charging case never counts, because it is not worn.
- **Hysteresis.** A notice that showed stays until the level reaches the threshold plus 5 points, so 25 percent at the default. A level that hovers around the threshold does not post it again and again.
- **Dismiss.** Clicking the notice hides it for 4 hours of `CLOCK_MONOTONIC`, which counts time asleep. It comes back after that if the battery is still under the clear level. Charging to the clear level ends the dismissal, so the next low battery shows at once.
- **Which notice.** Only connected accessories show. With several low, the lowest level shows. A dismissal holds while the accessory is away and after it reconnects.
- **Switched off.** With the notice off, nothing shows. The low and dismissed states are still kept, so turning it on again shows the right notice.
- **Pill order.** A level, an archive operation and a low disk or low battery notice come first, then the battery notice, then the rest of the [pill order](island.md#invariants).
- **Noise control.** A command for the mode the headphones are in already reports it and changes nothing. With no connected headphones that report a listening mode, the island says so.

## Sources

Core owns the levels, the notice rules, the settings and the noise control modes. Mac reads them from macOS:

- `IOBluetooth.framework`, loaded at run time. `IOBluetoothDevice` gives the paired devices, their connection state, address and name, and their battery levels (`batteryPercentSingle`, `Left`, `Right`, `Case`). Its connect and disconnect notifications drive the reads.
- Keyboards, mice and trackpads report no level through IOBluetooth. Their `BatteryPercent` comes from the I/O Registry's `AppleDeviceManagementHIDEventService` entries, read with `ioreg` off the main thread and matched by address.
- The listening mode is `IOBluetoothDevice`'s `listeningMode` and `setListeningMode:`, with 1 Off, 2 Active Noise Cancellation, 3 Transparency and 4 Adaptive. The integer width is read from the method's type encoding at run time.

These IOBluetooth methods are not public API. A method a macOS version lacks gives no level or no noise control instead of failing.

## Limits

- Islandcast cannot tell which modes a pair of headphones offers, so all four commands are always listed. Headphones without Adaptive may ignore that command.
- A level that drops while an accessory stays connected is seen at the next read: the next connect or disconnect, or the next time the launcher opens.

## Native host

The app starts one accessory observer and removes its connect, disconnect and wake registrations at shutdown. A launcher open asks for one refresh. The host coalesces events during a HID read and feeds the newest levels to the same core battery watch. It keeps at most one dismissal deadline. After waking from sleep it reads again only if that deadline is due. The native Bluetooth snapshot reports the current notice and levels for connected accessories.
