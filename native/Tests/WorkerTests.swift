import Darwin
import Foundation
import os
import XCTest

final class WorkerTests: XCTestCase {
    func testSpawnClosesUnrelatedDescriptorsAndReaps() throws {
        let source = open("/dev/null", O_RDONLY | O_CLOEXEC)
        guard source >= 0 else { throw POSIXError(.EIO) }
        defer { close(source) }
        let unrelated = fcntl(source, F_DUPFD, 40)
        guard unrelated >= 0 else { throw POSIXError(.EIO) }
        defer { close(unrelated) }

        let child = try WorkerChild.spawn(
            executable: "/bin/sh",
            arguments: ["-c", "test ! -e /dev/fd/\(unrelated) && printf ready >&3"]
        )
        XCTAssertEqual(fcntl(child.connection.fileDescriptor, F_GETFD), FD_CLOEXEC)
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
    func testRevocationInvalidatesMicrophoneAndFinderLeases() async throws {
        let job: UInt64 = 41
        let leases = PrivacyLeases(requestAccess: { _ in true }, authorized: { _ in true }, finder: .init(
            access: { _ in true },
            send: { _ in NSAppleEventDescriptor(string: "unexpected reply") }
        ))
        let microphone = await leases.request(.microphone, for: job)
        let finder = await leases.request(.finder, for: job)
        let microphoneLease = try XCTUnwrap(microphone)
        let finderLease = try XCTUnwrap(finder)

        leases.revoke(job: job)

        XCTAssertThrowsError(try leases.perform(microphoneLease, for: job, service: .microphone) {}) {
            XCTAssertEqual($0 as? PrivacyLeases.Failure, .invalidLease)
        }
        do {
            _ = try await leases.sendFinderEvent(finderLease, for: job, eventClass: 0, eventID: 0, parameters: [:])
            XCTFail("Revoked Finder lease was accepted")
        } catch PrivacyLeases.Failure.invalidLease {
        } catch {
            XCTFail("Expected invalidLease, got \(error)")
        }
    }

    @MainActor
    func testCancelledFinderRequestSkipsAccessWhenItsTurnStarts() async {
        let calls = OSAllocatedUnfairLock(initialState: [Bool]())
        let releasePrompt = DispatchSemaphore(value: 0)
        let (events, signal) = AsyncStream<Void>.makeStream()
        let leases = PrivacyLeases(finder: .init(access: { prompt in
            let count = calls.withLock {
                $0.append(prompt)
                return $0.count
            }
            if count == 2 && prompt {
                signal.yield(())
                XCTAssertEqual(releasePrompt.wait(timeout: .now() + .seconds(5)), .success)
                return true
            }
            return false
        }, send: { _ in NSAppleEventDescriptor(string: "unexpected reply") }))

        let first = Task { await leases.request(.finder, for: 41) }
        var iterator = events.makeAsyncIterator()
        _ = await iterator.next()
        let waiting = Task {
            signal.yield(())
            return await leases.request(.finder, for: 42)
        }
        _ = await iterator.next()
        waiting.cancel()
        releasePrompt.signal()

        let granted = await first.value
        let cancelled = await waiting.value
        XCTAssertNotNil(granted)
        XCTAssertNil(cancelled)
        XCTAssertEqual(calls.withLock { $0 }, [false, true])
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

        let accessibility = await leases.request(.accessibility, for: job)
        let accessibilityLease = try XCTUnwrap(accessibility)
        allowed = false
        XCTAssertThrowsError(try leases.perform(accessibilityLease, for: job, service: .accessibility) { XCTFail() }) {
            XCTAssertEqual($0 as? PrivacyLeases.Failure, .accessLost)
        }
        XCTAssertEqual(requests, 3)
    }
}
