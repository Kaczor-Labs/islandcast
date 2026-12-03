@preconcurrency import ApplicationServices
import AVFoundation
import CoreGraphics
import Dispatch
import Foundation
import os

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

    struct FinderAutomation: Sendable {
        let access: @Sendable (_ prompt: Bool) -> Bool
        let send: @Sendable (NSAppleEventDescriptor) throws -> NSAppleEventDescriptor

        static let system = FinderAutomation(access: SystemPrivacy.finderAccess, send: {
            try $0.sendEvent(options: [.waitForReply, .neverInteract], timeout: 2)
        })
    }

    // The operation owns its fresh request descriptor and returns the reply after it finishes.
    private struct OwnedFinderEvent: @unchecked Sendable {
        let descriptor: NSAppleEventDescriptor
    }

    private static let finderQueue = DispatchQueue(label: "islandcast.finder-events", qos: .userInitiated)

    private static func onFinderQueue<T: Sendable>(_ operation: @escaping @Sendable () throws -> T) async throws -> T {
        let cancelled = OSAllocatedUnfairLock(initialState: false)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                finderQueue.async {
                    if cancelled.withLock({ $0 }) {
                        continuation.resume(throwing: CancellationError())
                    } else {
                        continuation.resume(with: Result(catching: operation))
                    }
                }
            }
        } onCancel: {
            cancelled.withLock { $0 = true }
        }
    }

    private var tokens: [Scope: UUID] = [:]
    private let requestAccess: (Service) async -> Bool
    private let authorized: (Service) -> Bool
    private let finder: FinderAutomation

    convenience init(finder: FinderAutomation = .system) {
        self.init(requestAccess: { service in
            if service == .finder {
                return (try? await Self.onFinderQueue {
                    finder.access(false) || finder.access(true)
                }) ?? false
            }
            return await SystemPrivacy.request(service)
        }, authorized: SystemPrivacy.authorized, finder: finder)
    }

    init(requestAccess: @escaping (Service) async -> Bool, authorized: @escaping (Service) -> Bool,
         finder: FinderAutomation = .system) {
        self.requestAccess = requestAccess
        self.authorized = authorized
        self.finder = finder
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
        guard service != .finder else { throw Failure.invalidLease }
        try consume(lease, for: job, service: service)
        guard authorized(service) else { throw Failure.accessLost }
        return try operation()
    }

    private func consume(_ lease: Lease, for job: UInt64, service: Service) throws {
        let scope = Scope(job: job, service: service)
        guard lease.job == job, lease.service == service, tokens[scope] == lease.token else {
            throw Failure.invalidLease
        }
        tokens.removeValue(forKey: scope)
    }

    func sendFinderEvent(
        _ lease: Lease, for job: UInt64, eventClass: AEEventClass, eventID: AEEventID,
        parameters: [AEKeyword: NSAppleEventDescriptor]
    ) async throws -> NSAppleEventDescriptor {
        try Task.checkCancellation()
        try consume(lease, for: job, service: .finder)
        let event = NSAppleEventDescriptor(
            eventClass: eventClass, eventID: eventID, targetDescriptor: SystemPrivacy.finder,
            returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID)
        )
        for (key, value) in parameters { event.setParam(value, forKeyword: key) }
        let request = OwnedFinderEvent(descriptor: event)
        let finder = self.finder
        let reply = try await Self.onFinderQueue {
            guard finder.access(false) else { throw Failure.accessLost }
            return OwnedFinderEvent(descriptor: try finder.send(request.descriptor))
        }
        return reply.descriptor
    }
}

@MainActor
private enum SystemPrivacy {
    nonisolated static var finder: NSAppleEventDescriptor { NSAppleEventDescriptor(bundleIdentifier: "com.apple.finder") }

    static func authorized(_ service: PrivacyLeases.Service) -> Bool {
        switch service {
        case .screenRecording: CGPreflightScreenCaptureAccess()
        case .microphone: AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
        case .accessibility: AXIsProcessTrusted()
        case .finder: false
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
            return false
        }
    }

    nonisolated static func finderAccess(prompt: Bool) -> Bool {
        let target = finder
        return withExtendedLifetime(target) {
            AEDeterminePermissionToAutomateTarget(target.aeDesc, typeWildCard, typeWildCard, prompt) == noErr
        }
    }
}
