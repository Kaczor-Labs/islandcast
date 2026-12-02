@preconcurrency import ApplicationServices
import AVFoundation
import CoreGraphics
import Foundation

@MainActor
final class PrivacyLeases {
    enum Service: Hashable {
        case screenRecording
        case microphone
        case accessibility
        case finder
    }

    struct Lease {
        fileprivate let job: UInt64
        fileprivate let service: Service
        fileprivate let token: UUID
    }

    enum Failure: Error {
        case invalidLease
        case accessLost
    }

    private struct Scope: Hashable {
        let job: UInt64
        let service: Service
    }

    private var tokens: [Scope: UUID] = [:]
    private let requestAccess: (Service) async -> Bool
    private let authorized: (Service) -> Bool

    convenience init() {
        self.init(requestAccess: SystemPrivacy.request, authorized: SystemPrivacy.authorized)
    }

    init(requestAccess: @escaping (Service) async -> Bool, authorized: @escaping (Service) -> Bool) {
        self.requestAccess = requestAccess
        self.authorized = authorized
    }

    // Only the app calls this after a user action. A newer request replaces the previous lease.
    func request(_ service: Service, for job: UInt64) async -> Lease? {
        guard job != 0 else { return nil }
        let scope = Scope(job: job, service: service)
        let token = UUID()
        tokens[scope] = token
        let granted = await requestAccess(service)
        guard tokens[scope] == token else { return nil }
        guard granted, !Task.isCancelled else {
            tokens.removeValue(forKey: scope)
            return nil
        }
        return Lease(job: job, service: service, token: token)
    }

    func revoke(job: UInt64) {
        tokens = tokens.filter { $0.key.job != job }
    }

    // Consume a lease and start the protected operation in the app on the same actor turn.
    func perform<T>(_ lease: Lease, for job: UInt64, service: Service, operation: () throws -> T) throws -> T {
        let scope = Scope(job: job, service: service)
        guard lease.job == job, lease.service == service, tokens[scope] == lease.token else {
            throw Failure.invalidLease
        }
        tokens.removeValue(forKey: scope)
        guard authorized(service) else { throw Failure.accessLost }
        return try operation()
    }

    func sendFinderEvent(
        _ lease: Lease, for job: UInt64, eventClass: AEEventClass, eventID: AEEventID,
        parameters: [AEKeyword: NSAppleEventDescriptor]
    ) throws -> NSAppleEventDescriptor {
        try perform(lease, for: job, service: .finder) {
            let event = NSAppleEventDescriptor(
                eventClass: eventClass, eventID: eventID, targetDescriptor: SystemPrivacy.finder,
                returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID)
            )
            for (key, value) in parameters { event.setParam(value, forKeyword: key) }
            return try event.sendEvent(options: [.waitForReply, .neverInteract], timeout: 2)
        }
    }
}

@MainActor
private enum SystemPrivacy {
    static var finder: NSAppleEventDescriptor { NSAppleEventDescriptor(bundleIdentifier: "com.apple.finder") }

    static func authorized(_ service: PrivacyLeases.Service) -> Bool {
        switch service {
        case .screenRecording: CGPreflightScreenCaptureAccess()
        case .microphone: AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
        case .accessibility: AXIsProcessTrusted()
        case .finder: finderAccess(prompt: false)
        }
    }

    static func request(_ service: PrivacyLeases.Service) async -> Bool {
        if authorized(service) { return true }
        switch service {
        case .screenRecording:
            return CGRequestScreenCaptureAccess()
        case .microphone:
            return await AVCaptureDevice.requestAccess(for: .audio)
        case .accessibility:
            let options = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true]
            return AXIsProcessTrustedWithOptions(options as CFDictionary)
        case .finder:
            return finderAccess(prompt: true)
        }
    }

    private static func finderAccess(prompt: Bool) -> Bool {
        let target = finder
        return withExtendedLifetime(target) {
            AEDeterminePermissionToAutomateTarget(target.aeDesc, typeWildCard, typeWildCard, prompt) == noErr
        }
    }
}
