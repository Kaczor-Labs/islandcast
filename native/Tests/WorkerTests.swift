import Darwin
import Foundation
import os
import XCTest

final class WorkerTests: XCTestCase {
    func testSpawnClosesUnrelatedDescriptorsAndReaps() throws {
        let source = open("/dev/null", O_RDONLY)
        guard source >= 0 else { throw POSIXError(.EIO) }
        defer { close(source) }
        let unrelated = fcntl(source, F_DUPFD, 40)
        guard unrelated >= 0 else { throw POSIXError(.EIO) }
        defer { close(unrelated) }

        let child = try WorkerChild.spawn(
            executable: "/bin/sh",
            arguments: ["-c", "test ! -e /dev/fd/\(unrelated) && printf ready >&3"]
        )
        let pid = child.pid
        var ready = pollfd(fd: child.connection.fileDescriptor, events: Int16(POLLIN), revents: 0)
        guard poll(&ready, 1, 2_000) == 1 else { return XCTFail("The child did not report its descriptors") }
        let reply = try XCTUnwrap(child.connection.read(upToCount: 5))
        XCTAssertEqual(reply, Data("ready".utf8))
        child.reap()
        var status: Int32 = 0
        XCTAssertEqual(waitpid(pid, &status, WNOHANG), -1)
        XCTAssertEqual(errno, ECHILD)
    }

    func testExitedChildIsReapedEvenWhenRepliesAreNeverDrained() throws {
        let child = try WorkerChild.spawn(executable: "/usr/bin/true", arguments: [])
        let deadline = ContinuousClock.now + .seconds(1)
        while kill(child.pid, 0) == 0 && ContinuousClock.now < deadline {
            usleep(1_000)
        }
        XCTAssertEqual(kill(child.pid, 0), -1)
        XCTAssertEqual(errno, ESRCH)
        withExtendedLifetime(child) {}
    }

    func testCancellationKillsDescendantsHoldingTheSocket() throws {
        let child = try WorkerChild.spawn(
            executable: "/bin/sh",
            arguments: ["-c", "/bin/sleep 600 & printf ready >&3; wait"]
        )
        let fd = child.connection.fileDescriptor
        var readiness = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        guard poll(&readiness, 1, 2_000) == 1 else {
            return XCTFail("The child did not start its command")
        }
        XCTAssertEqual(try child.connection.read(upToCount: 5), Data("ready".utf8))
        child.reap(graceful: false)
        XCTAssertEqual(poll(&readiness, 1, 2_000), 1)
        XCTAssertNil(try child.connection.read(upToCount: 1))
        var status: Int32 = 0
        XCTAssertEqual(waitpid(child.pid, &status, WNOHANG), -1)
        XCTAssertEqual(errno, ECHILD)
    }

    @MainActor
    func testFinderConsentAndSendRunOffTheMainThread() async throws {
        let consent = OSAllocatedUnfairLock(initialState: false)
        let leases = PrivacyLeases(finder: .init(access: { prompt in
            XCTAssertFalse(Thread.isMainThread, "Apple Events consent must run off the main thread")
            return consent.withLock {
                if prompt { $0 = true }
                return $0
            }
        }, send: { _ in
            XCTAssertFalse(Thread.isMainThread, "Waiting for a Finder reply must run off the main thread")
            return NSAppleEventDescriptor(string: "reply")
        }))
        let granted = await leases.request(.finder, for: 41)
        let lease = try XCTUnwrap(granted)
        let reply = try await leases.sendFinderEvent(lease, for: 41, eventClass: 0, eventID: 0, parameters: [:])
        XCTAssertEqual(reply.stringValue, "reply")
        do {
            _ = try await leases.sendFinderEvent(lease, for: 41, eventClass: 0, eventID: 0, parameters: [:])
            XCTFail("Finder lease was reused")
        } catch PrivacyLeases.Failure.invalidLease {
        } catch {
            XCTFail("Expected invalidLease, got \(error)")
        }
    }

    @MainActor
    func testFinderPermissionLossPreventsSending() async throws {
        let authorized = OSAllocatedUnfairLock(initialState: true)
        let leases = PrivacyLeases(finder: .init(access: { _ in
            authorized.withLock { $0 }
        }, send: { _ in
            XCTFail("Sent a Finder event after permission was lost")
            return NSAppleEventDescriptor(string: "unexpected reply")
        }))
        let granted = await leases.request(.finder, for: 41)
        let lease = try XCTUnwrap(granted)
        authorized.withLock { $0 = false }
        do {
            _ = try await leases.sendFinderEvent(lease, for: 41, eventClass: 0, eventID: 0, parameters: [:])
            XCTFail("Finder permission loss was ignored")
        } catch PrivacyLeases.Failure.accessLost {
        } catch {
            XCTFail("Expected accessLost, got \(error)")
        }
    }

    @MainActor
    func testRevocationWhileConsentIsPendingDoesNotMintALease() async {
        let id: UInt64 = 41
        let (pending, signal) = AsyncStream<Void>.makeStream()
        var permission: CheckedContinuation<Bool, Never>?
        let leases = PrivacyLeases(requestAccess: { _ in
            await withCheckedContinuation { continuation in
                permission = continuation
                signal.yield(())
            }
        }, authorized: { _ in true })
        let request = Task { await leases.request(.screenRecording, for: id) }
        var events = pending.makeAsyncIterator()
        _ = await events.next()
        leases.revoke(job: id)
        permission?.resume(returning: true)
        let lease = await request.value
        XCTAssertNil(lease)
    }

    @MainActor
    func testLeasesRequireConsentAndAreJobScopedAndSingleUse() async throws {
        let job: UInt64 = 41
        var allowed = false
        var requests = 0
        let leases = PrivacyLeases(requestAccess: { _ in
            requests += 1
            return allowed
        }, authorized: { _ in allowed })
        let denied = await leases.request(.microphone, for: job)
        XCTAssertNil(denied)
        allowed = true
        let granted = await leases.request(.microphone, for: job)
        let lease = try XCTUnwrap(granted)
        XCTAssertThrowsError(try leases.perform(lease, for: job + 1, service: .microphone) { XCTFail() })
        XCTAssertThrowsError(try leases.perform(lease, for: job, service: .screenRecording) { XCTFail() })
        XCTAssertEqual(try leases.perform(lease, for: job, service: .microphone) { 42 }, 42)
        XCTAssertThrowsError(try leases.perform(lease, for: job, service: .microphone) { XCTFail() })

        let second = await leases.request(.finder, for: job)
        leases.revoke(job: job)
        XCTAssertThrowsError(try leases.perform(XCTUnwrap(second), for: job, service: .finder) { XCTFail() })

        let third = await leases.request(.accessibility, for: job)
        allowed = false
        XCTAssertThrowsError(try leases.perform(XCTUnwrap(third), for: job, service: .accessibility) { XCTFail() })
        XCTAssertEqual(requests, 4)
    }
}
