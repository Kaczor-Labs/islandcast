import Foundation

@MainActor
enum CaptureGrant {
    static func run<T>(
        _ leases: PrivacyLeases, job: UInt64, service: PrivacyLeases.Service = .screenRecording,
        operation: @MainActor () async throws -> T
    ) async throws -> T {
        defer { leases.revoke(job: job) }
        guard let lease = await leases.request(service, for: job) else {
            try Task.checkCancellation()
            throw denial(service)
        }
        try Task.checkCancellation()
        do {
            try leases.perform(lease, for: job, service: service) {}
        } catch PrivacyLeases.Failure.accessLost {
            throw denial(service)
        }
        return try await operation()
    }

    private static func denial(_ service: PrivacyLeases.Service) -> CaptureFailure {
        service == .microphone ? .microphoneDenied : .denied
    }
}
