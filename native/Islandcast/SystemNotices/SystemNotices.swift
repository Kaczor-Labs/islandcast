import AppKit
import IOKit.ps

@MainActor
final class SystemNotices {
    struct Reading {
        enum Power: String { case none, battery, external }
        var power = Power.none
        var percent: UInt8 = 0
        var bytes: UInt64?
    }

    struct Reply: Decodable {
        let badge: String?
        let symbol: String?
        let battery: Bool
    }

    private let core: NativeCore
    private let read: () -> Reading
    private let now: () -> UInt64
    private var powerObservation: PowerObservation?
    private var observers: [any NSObjectProtocol] = []
    private(set) var reply: Reply?
    var onBadge: (String?, String?) -> Void = { _, _ in }

    init(core: NativeCore, read: @escaping () -> Reading = { SystemNotices.systemReading() },
         now: @escaping () -> UInt64 = { UInt64(Date().timeIntervalSince1970) }) {
        self.core = core
        self.read = read
        self.now = now
    }

    func start() {
        guard observers.isEmpty else { return }
        powerObservation = PowerObservation(owner: self)
        let center = NSWorkspace.shared.notificationCenter
        observers = [NSWorkspace.didWakeNotification, NSWorkspace.didMountNotification,
                     NSWorkspace.didUnmountNotification, NSWorkspace.didRenameVolumeNotification].map { name in
            center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.sample() }
            }
        }
        sample()
    }

    func stop() {
        powerObservation = nil
        for observer in observers { NSWorkspace.shared.notificationCenter.removeObserver(observer) }
        observers.removeAll()
    }

    func sample() {
        let reading = read()
        update("read", ["power": reading.power.rawValue, "percent": reading.percent,
                        "free_bytes": reading.bytes as Any? ?? NSNull()])
    }

    func configure(_ settings: [String: Any]) {
        update("settings", ["settings": settings])
    }

    func dismiss() {
        guard let reply, reply.badge != nil else { return }
        update(reply.battery ? "dismiss_battery" : "dismiss_disk")
    }

    private func update(_ event: String, _ fields: [String: Any] = [:]) {
        let result: Reply? = core.update(fields.merging(["kind": "system_notice", "event": event, "now": now()]) { _, new in new })
        guard let result else { return }
        let changed = reply?.badge != result.badge
        reply = result
        if changed { onBadge(result.badge, result.symbol) }
    }

    private static func systemReading() -> Reading {
        var result = Reading()
        var disk = statvfs()
        if statvfs("/", &disk) == 0 { result.bytes = UInt64(disk.f_bavail) * UInt64(disk.f_frsize) }
        guard let info = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
              let list = IOPSCopyPowerSourcesList(info)?.takeRetainedValue() as? [CFTypeRef] else { return result }
        for item in list {
            guard let battery = IOPSGetPowerSourceDescription(info, item)?.takeUnretainedValue() as? [String: Any],
                  battery[kIOPSTypeKey] as? String == kIOPSInternalBatteryType,
                  let current = battery[kIOPSCurrentCapacityKey] as? Int,
                  let max = battery[kIOPSMaxCapacityKey] as? Int, max > 0 else { continue }
            let charging = battery[kIOPSIsChargingKey] as? Bool ?? false
            let onBattery = battery[kIOPSPowerSourceStateKey] as? String == kIOPSBatteryPowerValue
            result.power = onBattery && !charging ? .battery : .external
            let percent = (Double(current) / Double(max) * 100).rounded()
            result.percent = UInt8(min(100, Swift.max(0, percent)))
            break
        }
        return result
    }
}


private final class PowerObservation {
    @MainActor
    private final class Context {
        weak var owner: SystemNotices?

        init(owner: SystemNotices) { self.owner = owner }
    }

    private let context: Context
    private let source: CFRunLoopSource

    @MainActor
    init?(owner: SystemNotices) {
        let context = Context(owner: owner)
        guard let source = IOPSNotificationCreateRunLoopSource({ info in
            guard let info else { return }
            MainActor.assumeIsolated {
                Unmanaged<Context>.fromOpaque(info).takeUnretainedValue().owner?.sample()
            }
        }, Unmanaged.passUnretained(context).toOpaque())?.takeRetainedValue() else { return nil }
        self.context = context
        self.source = source
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
    }

    deinit {
        CFRunLoopSourceInvalidate(source)
        // Keep the context alive until any in-flight main run loop callback returns.
        DispatchQueue.main.async { [context] in withExtendedLifetime(context) {} }
    }
}
