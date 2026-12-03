import AVFoundation
import CIslandcast
import Darwin
import Dispatch
import Foundation
import os
import XCTest

final class EntryPointTests: XCTestCase {
    func testPushAndWorkerDispatchWithoutAnApplicationHost() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let socket = home.appendingPathComponent(".local/state/islandcast/island.sock")
        try FileManager.default.createDirectory(at: socket.deletingLastPathComponent(), withIntermediateDirectories: true)
        let listener = try listen(at: socket.path)
        defer { close(listener) }

        let push = try run(["push", "--kind", "clear-all"], home: home)
        var readable = pollfd(fd: listener, events: Int16(POLLIN), revents: 0)
        guard poll(&readable, 1, 5_000) == 1 else {
            if push.0.isRunning { push.0.terminate() }
            XCTFail("Push did not connect")
            return
        }
        let client = accept(listener, nil, nil)
        guard client >= 0 else {
            if push.0.isRunning { push.0.terminate() }
            XCTFail("Could not accept push")
            return
        }
        defer { close(client) }
        let connection = FileHandle(fileDescriptor: client)
        var timeout = timeval(tv_sec: 2, tv_usec: 0)
        XCTAssertEqual(setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size)), 0)
        let expected = Data("{\"v\":1,\"event\":{\"kind\":\"clear_all\"}}\n".utf8)
        var request = Data(count: expected.count)
        let count = request.withUnsafeMutableBytes { bytes in
            recv(client, bytes.baseAddress, bytes.count, MSG_WAITALL)
        }
        XCTAssertEqual(count, expected.count)
        XCTAssertEqual(request, expected)
        try connection.write(contentsOf: Data("ok\n".utf8))
        XCTAssertEqual(shutdown(client, SHUT_WR), 0)
        XCTAssertEqual(finish(push).0, 0)

        let invalid = finish(try run(["push", "--kind", "missing"], home: home))
        XCTAssertEqual(invalid.0, 2)
        XCTAssertTrue(invalid.1.contains("unknown kind missing"))
        let worker = finish(try run(["--worker"], home: home))
        XCTAssertEqual(worker.0, 2)
        XCTAssertTrue(worker.1.hasPrefix("islandcast --worker:"))
    }

    func testWorkerDrainsExactlyOneSelfSpawnedJob() throws {
        let executable = Bundle(for: Self.self).bundleURL.deletingLastPathComponent()
            .appendingPathComponent("Islandcast.app/Contents/MacOS/islandcast")
        let job = try WorkerJob(id: 1, kind: UInt8(IC_WORKER_WEB),
                                input: Data("https://example.org/?utm_source=test".utf8),
                                executable: executable)
        let hello = try XCTUnwrap(job.next())
        XCTAssertEqual(hello.message, UInt8(IC_WORKER_HELLO))
        XCTAssertEqual(hello.sequence, 1)
        let done = try XCTUnwrap(job.next())
        XCTAssertEqual(done.message, UInt8(IC_WORKER_DONE))
        XCTAssertEqual(done.sequence, 2)
        XCTAssertEqual(done.data, Data("https://example.org/".utf8))
        XCTAssertNil(try job.next())
    }

    func testMediaWorkerStagesRetinaPNGAndCancelsBeforePublishing() throws {
        let folder = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = folder.appendingPathComponent("still.rgba")
        let destination = folder.appendingPathComponent("Still.png")
        try Data(repeating: 255, count: 8 * 8 * 4).write(to: source)
        try Data("existing".utf8).write(to: destination)
        let executable = Bundle(for: Self.self).bundleURL.deletingLastPathComponent()
            .appendingPathComponent("Islandcast.app/Contents/MacOS/islandcast")
        let payload = Data("media:1\n".utf8) + (try JSONSerialization.data(withJSONObject: [
            "op": "still", "source": source.path, "destination": destination.path,
            "width": 8, "height": 8, "scale": 2.0
        ]))

        for cancel in [true, false] {
            let job = try WorkerJob(id: 1, kind: UInt8(IC_WORKER_MEDIA), input: payload, executable: executable)
            XCTAssertEqual(try job.next()?.message, UInt8(IC_WORKER_HELLO))
            let question = try XCTUnwrap(job.next())
            XCTAssertEqual(question.message, UInt8(IC_WORKER_QUESTION), String(decoding: question.data, as: UTF8.self))
            guard question.message == IC_WORKER_QUESTION else { return }
            let published = folder.appendingPathComponent("Still (1).png")
            XCTAssertFalse(FileManager.default.fileExists(atPath: published.path))
            if cancel {
                job.cancel()
                XCTAssertEqual(try job.next()?.message, UInt8(IC_WORKER_ERROR))
                XCTAssertFalse(FileManager.default.fileExists(atPath: published.path))
            } else {
                try job.answer(question: question.sequence, data: Data("publish".utf8))
                let result = try XCTUnwrap(job.next())
                XCTAssertEqual(result.message, UInt8(IC_WORKER_DONE))
                XCTAssertEqual(String(decoding: result.data, as: UTF8.self), published.path)
                let png = try Data(contentsOf: published)
                XCTAssertEqual(png.prefix(8), Data([137, 80, 78, 71, 13, 10, 26, 10]))
                let density = try XCTUnwrap(png.range(of: Data("pHYs".utf8)))
                XCTAssertEqual(Array(png[density.upperBound..<(density.upperBound + 4)]), [0, 0, 22, 37])
            }
            XCTAssertNil(try job.next())
            XCTAssertEqual(try Data(contentsOf: destination), Data("existing".utf8))
            XCTAssertFalse(try FileManager.default.contentsOfDirectory(atPath: folder.path).contains {
                $0.hasPrefix(".islandcast-pending-")
            })
        }
    }

    func testMediaWorkerRecoversAndConvertsPendingMovie() throws {
        let folder = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = folder.appendingPathComponent("pending-2147483647-\(UUID().uuidString).mov")
        let destination = folder.appendingPathComponent("Recovered.mp4")
        try writeFakeMovie(to: source)
        let executable = Bundle(for: Self.self).bundleURL.deletingLastPathComponent()
            .appendingPathComponent("Islandcast.app/Contents/MacOS/islandcast")
        let payload = Data("media:1\n".utf8) + (try JSONSerialization.data(withJSONObject: [
            "op": "movie", "source": source.path, "destination": destination.path, "recover": true
        ]))
        let job = try WorkerJob(id: 1, kind: UInt8(IC_WORKER_MEDIA), input: payload, executable: executable)
        XCTAssertEqual(try job.next()?.message, UInt8(IC_WORKER_HELLO))
        let question = try XCTUnwrap(job.next())
        XCTAssertEqual(question.message, UInt8(IC_WORKER_QUESTION), String(decoding: question.data, as: UTF8.self))
        guard question.message == IC_WORKER_QUESTION else { return }
        XCTAssertTrue(FileManager.default.fileExists(atPath: source.path))
        try job.answer(question: question.sequence, data: Data("publish".utf8))
        XCTAssertEqual(try job.next()?.message, UInt8(IC_WORKER_DONE))
        XCTAssertNil(try job.next())
        XCTAssertFalse(FileManager.default.fileExists(atPath: source.path))
        let bytes = try Data(contentsOf: destination)
        XCTAssertEqual(String(decoding: bytes[4..<8], as: UTF8.self), "ftyp")
    }

    private func writeFakeMovie(to url: URL) throws {
        let writer = try AVAssetWriter(outputURL: url, fileType: .mov)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: 32, AVVideoHeightKey: 32
        ])
        let frames = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA
        ])
        writer.add(input)
        guard writer.startWriting() else { throw try XCTUnwrap(writer.error) }
        writer.startSession(atSourceTime: .zero)
        let pool = try XCTUnwrap(frames.pixelBufferPool)
        var pixelBuffer: CVPixelBuffer?
        XCTAssertEqual(CVPixelBufferPoolCreatePixelBuffer(nil, pool, &pixelBuffer), kCVReturnSuccess)
        let frame = try XCTUnwrap(pixelBuffer)
        CVPixelBufferLockBaseAddress(frame, [])
        if let address = CVPixelBufferGetBaseAddress(frame) {
            memset(address, 255, CVPixelBufferGetDataSize(frame))
        }
        CVPixelBufferUnlockBaseAddress(frame, [])
        XCTAssertTrue(frames.append(frame, withPresentationTime: .zero))
        XCTAssertTrue(frames.append(frame, withPresentationTime: CMTime(value: 1, timescale: 2)))
        writer.endSession(atSourceTime: CMTime(value: 1, timescale: 1))
        input.markAsFinished()
        let finished = expectation(description: "fake movie finished")
        writer.finishWriting { finished.fulfill() }
        wait(for: [finished], timeout: 5)
        XCTAssertEqual(writer.status, .completed)
    }

    @MainActor
    func testUsageHostChecksOnlyVisibleDueAccountsAndRefreshesAll() async throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let tool = try script("""
            printf 'check\\n' >> "$(dirname "$0")/checks"
            IFS= read -r initialize
            IFS= read -r initialized
            IFS= read -r usage
            printf '%s\\n' '{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":8,"windowDurationMins":300}}}}'
            """, under: home)
        let first = "00000000-0000-0000-0000-000000000001"
        let second = "00000000-0000-0000-0000-000000000002"
        let accounts = [first, second].map {
            ["id": $0, "provider": "codex", "label": $0, "binary": tool.path]
        }
        try JSONSerialization.data(withJSONObject: ["accounts": accounts])
            .write(to: home.appendingPathComponent("ai-usage-accounts.json"))
        try Data("""
        {"entries":{"\(first)":{"checked_at":100},"\(second)":{"checked_at":101}}}
        """.utf8).write(to: home.appendingPathComponent("ai-usage-cache.json"))
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: Array(home.path.utf8)))
        defer { core.close() }
        var now: Int64 = 159
        let page = UsagePage(core: core, now: { now }, executable: workerExecutable)
        let checks = home.appendingPathComponent("checks")
        XCTAssertNil(page.refresh())
        XCTAssertNil(page.open())
        XCTAssertFalse(FileManager.default.fileExists(atPath: checks.path))
        page.close()

        now = 160
        await page.open()?.value
        XCTAssertEqual(page.cards[0].windows.first?.remaining_percent, 92)
        XCTAssertTrue(page.cards[1].windows.isEmpty)
        XCTAssertEqual(try String(contentsOf: checks, encoding: .utf8), "check\n")
        await page.refresh()?.value
        XCTAssertEqual(page.cards[1].windows.first?.remaining_percent, 92)
        XCTAssertEqual(try String(contentsOf: checks, encoding: .utf8), "check\ncheck\ncheck\n")
        page.close()
        XCTAssertNil(page.refresh())
    }

    @MainActor
    func testScriptHostPreparesReturnsCappedOutputAndRemovesAttempt() async throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        _ = try script("""
            # @raycast.title Fixture
            # @raycast.mode fullOutput
            # @raycast.argument1 {"type":"text","placeholder":"Value","percentEncoded":true}
            printf '%s\\n' "$1"
            /usr/bin/head -c 300000 /dev/zero
            /usr/bin/head -c 300000 /dev/zero >&2
            exit 4
            """, under: home)
        let commands = ScriptCommands(executable: workerExecutable, attempts: home,
                                      root: Array(home.path.utf8))
        try await commands.scan(directory: home)
        let id = try XCTUnwrap(commands.commands.first?.id)
        let plan = try await commands.prepare(id, arguments: ["Value": "one & two"])
        let output = try await commands.run(plan)
        let argument = Data("one%20%26%20two\n".utf8)
        XCTAssertEqual(output.stdout.prefix(argument.count), argument)
        XCTAssertEqual(output.stdout.count, 256 * 1024)
        XCTAssertEqual(output.stderr.count, 256 * 1024)
        XCTAssertTrue(output.truncated)
        let presentation = try await commands.present(plan, output: output)
        XCTAssertTrue(presentation.text?.contains("Output cut at 256 KB.") == true)
        XCTAssertTrue(presentation.text?.contains("Fixture failed (exit 4)") == true)
        await commands.stop()
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: home.path), ["fake-tool"])
    }

    @MainActor
    func testCancelledScriptScanKeepsTheLastCatalogue() async throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        _ = try script("""
            # @raycast.title Fixture
            # @raycast.mode compact
            """, under: home)
        let commands = ScriptCommands(root: Array(home.path.utf8))
        try await commands.scan(directory: home)
        let ids = commands.commands.map(\.id)
        XCTAssertEqual(ids.count, 1)

        let scan = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            do {
                try await commands.scan(directory: home)
                XCTFail("Cancelled scan returned a catalogue")
            } catch is CancellationError {}
        }
        try await scan.value
        XCTAssertEqual(commands.commands.map(\.id), ids)
        await commands.stop()
    }

    @MainActor
    func testScriptHostCancelReapsWorkerAndRemovesAttempt() async throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let ready = try SignalPipe(home)
        _ = try script("""
            # @raycast.title Fixture
            # @raycast.mode compact
            printf '%s %s\\n' "$PPID" "$$" > ready
            exec /bin/sleep 90
            """, under: home)
        let commands = ScriptCommands(executable: workerExecutable, attempts: home,
                                      root: Array(home.path.utf8))
        try await commands.scan(directory: home)
        let id = try XCTUnwrap(commands.commands.first?.id)
        let plan = try await commands.prepare(id, arguments: [:])
        let task = Task { try await commands.run(plan) }
        defer { task.cancel() }
        let pids = try await Task.detached { [fd = ready.fd] in
            var probe = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
            guard poll(&probe, 1, 2_000) == 1 else { throw POSIXError(.ETIMEDOUT) }
            var bytes = [UInt8](repeating: 0, count: 32)
            let count = read(fd, &bytes, bytes.count)
            guard count > 0 else { throw POSIXError(.EIO) }
            return String(decoding: bytes.prefix(count), as: UTF8.self).split(whereSeparator: \.isWhitespace)
                .compactMap { pid_t(String($0)) }
        }.value
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: home.path)
            .filter { $0.hasPrefix(".islandcast-script.") }.count, 1)
        task.cancel()
        do {
            _ = try await task.value
            XCTFail("Cancelled run returned output")
        } catch is CancellationError {}
        XCTAssertEqual(pids.count, 2)
        for pid in pids {
            XCTAssertEqual(kill(pid, 0), -1)
            XCTAssertEqual(errno, ESRCH)
        }
        await commands.stop()
        XCTAssertEqual(Set(try FileManager.default.contentsOfDirectory(atPath: home.path)), ["fake-tool", "ready"])
    }

    func testToolsWorkerStagesScriptOutput() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let stage = home.appendingPathComponent("attempt", isDirectory: true)
        try FileManager.default.createDirectory(at: stage, withIntermediateDirectories: false)
        let tool = try script("""
            # @raycast.title Fixture
            # @raycast.mode fullOutput
            # @raycast.argument1 {"type":"text","placeholder":"Value"}
            printf '%s' "$1"
            /usr/bin/head -c 300000 /dev/zero
            /usr/bin/head -c 300000 /dev/zero >&2
            exit 4
            """, under: home)
        let argument = "one argument; with punctuation"
        let job = try start(IC_WORKER_TOOLS, [
            "op": "script_command", "program": tool.path, "directory": home.path,
            "arguments": [argument], "stage": stage.path
        ])
        let result = try object(reply(job, until: IC_WORKER_DONE))
        XCTAssertNil(try job.next())
        XCTAssertEqual((result["exit"] as? [String: Int])?["code"], 4)
        XCTAssertEqual(result["truncated"] as? Bool, true)
        let stdout = try Data(contentsOf: stage.appendingPathComponent("stdout"))
        let stderr = try Data(contentsOf: stage.appendingPathComponent("stderr"))
        XCTAssertEqual(stdout.prefix(argument.utf8.count), Data(argument.utf8))
        XCTAssertEqual(stdout.count, 256 * 1024)
        XCTAssertEqual(stderr.count, 256 * 1024)
    }

    func testToolsWorkerReadsQuotaThroughTheCli() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let tool = try script("""
            test "$1" = app-server || exit 2
            IFS= read -r initialize
            IFS= read -r initialized
            IFS= read -r usage
            case "$usage" in *account/rateLimits/read*) ;; *) exit 3 ;; esac
            printf '%s\\n' '{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":8,"windowDurationMins":300}}}}'
            exec /bin/sleep 90
            """, under: home)
        let job = try start(IC_WORKER_TOOLS, [
            "op": "ai_usage", "now": 123,
            "account": ["id": "00000000-0000-0000-0000-000000000001", "provider": "codex",
                        "label": "Fixture", "binary": tool.path]
        ])
        let result = try object(reply(job, until: IC_WORKER_DONE))
        XCTAssertNil(try job.next())
        XCTAssertEqual(result["observed_at"] as? Int, 123)
        XCTAssertEqual((result["windows"] as? [[String: Any]])?.first?["remaining_percent"] as? Double, 92)
    }

    func testArchiveCanCancelWhileWaitingForPassword() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let archive = home.appendingPathComponent("source.zip")
        try Data("source".utf8).write(to: archive)
        let tool = try script("exit 5", under: home)
        let job = try start(IC_WORKER_TOOLS, [
            "op": "extract", "archive": archive.path, "tools": ["hatchzip": tool.path]
        ])
        let question = try reply(job, until: IC_WORKER_QUESTION)
        XCTAssertEqual(try object(question)["question"] as? String, "password")
        job.cancel()
        XCTAssertEqual(try reply(job, until: IC_WORKER_ERROR).data, Data("cancelled".utf8))
        XCTAssertEqual(try Data(contentsOf: archive), Data("source".utf8))
    }

    func testArchiveCanCancelDuringWriteWithoutChangingExistingOutput() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let input = home.appendingPathComponent("report.txt")
        let existing = home.appendingPathComponent("report.txt.zip")
        let fork = URL(fileURLWithPath: existing.path + "/..namedfork/rsrc")
        try Data("report".utf8).write(to: input)
        try Data("existing".utf8).write(to: existing)
        try Data("resource".utf8).write(to: fork, options: [])
        let ready = try SignalPipe(home)
        let tool = try script("""
            for output do :; done
            printf partial > "$output"
            printf ready > '\(ready.path)'
            exec /bin/sleep 600
            """, under: home)
        let job = try start(IC_WORKER_TOOLS, [
            "op": "compress", "format": "zip", "selection": [input.path],
            "tools": ["ditto": tool.path]
        ])
        try ready.wait()
        job.cancel()
        _ = try reply(job, until: IC_WORKER_ERROR)
        XCTAssertEqual(try Data(contentsOf: existing), Data("existing".utf8))
        XCTAssertEqual(try Data(contentsOf: fork), Data("resource".utf8))
        XCTAssertFalse(try FileManager.default.contentsOfDirectory(atPath: home.path)
            .contains { $0.hasPrefix(".islandcast-compress-") })
    }

    func testCancelKillsAToolThatIgnoresInterrupt() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let input = home.appendingPathComponent("source.txt")
        try Data("source".utf8).write(to: input)
        let ready = try SignalPipe(home)
        let hold = try SignalPipe(home, name: "hold")
        let tool = try script("""
            trap '' INT
            printf ready > '\(ready.path)'
            read -r line < '\(hold.path)'
            """, under: home)
        let job = try start(IC_WORKER_TOOLS, [
            "op": "compress", "format": "zip", "selection": [input.path], "tools": ["ditto": tool.path]
        ])
        try ready.wait()
        job.cancel()
        XCTAssertEqual(job.waitForExit(until: .now() + .seconds(2)), SIGKILL)
    }

    func testArchiveCancelWaitsForHatchZipCheckpoint() throws {
        try cancelSlowExtraction(inPlace: false)
    }

    func testArchiveCancelSalvagesInPlaceFiles() throws {
        try cancelSlowExtraction(inPlace: true)
    }

    private func cancelSlowExtraction(inPlace: Bool) throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let archive = home.appendingPathComponent("source.zip")
        try Data("source".utf8).write(to: archive)
        let ready = try SignalPipe(home)
        let tool = try script("""
            case "$1" in
            list) printf '%s\\n' '       3 B  notes.txt' '1 file, 3 B uncompressed, 300 B archive' ;;
            extract)
                if [ "$(/bin/ps -o pgid= -p $$ | /usr/bin/tr -d ' ')" != "$PPID" ]; then exit 1; fi
                /bin/sleep 600 &
                child=$!
                trap 'kill "$child" 2>/dev/null; wait "$child"; /bin/sleep 2; printf checkpoint > "$2.hatchzip"; exit 130' INT
                printf abc > "$4/notes.txt"
                printf ready > '\(ready.path)'
                wait "$child"
                ;;
            restore) [ -f "$2.hatchzip" ] || exit 1; exit 1 ;;
            esac
            """, under: home)
        let job = try start(IC_WORKER_TOOLS, [
            "op": "extract", "archive": archive.path, "tools": ["hatchzip": tool.path],
            "job": ["archive": archive.path, "id": UUID().uuidString,
                    "in_place": inPlace, "needs_password": false]
        ])
        try ready.wait()
        job.cancel()
        let result = try object(reply(job, until: IC_WORKER_ERROR))
        XCTAssertEqual(result["in_place"] as? Bool, inPlace)
        XCTAssertEqual(try Data(contentsOf: archive.appendingPathExtension("hatchzip")), Data("checkpoint".utf8))
        if inPlace {
            let salvaged = try XCTUnwrap(result["salvaged"] as? String)
            XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: salvaged)), Data("abc".utf8))
        } else {
            XCTAssertEqual(result["stopped_size"] as? Int, 6)
        }
    }

    func testDoneFromAFailedProcessIsRejected() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let tool = try script(#"""
            /bin/dd bs=1 count=23 <&3 2>/dev/null
            printf '\000\000\000\022\001\001\000\000\000\000\000\000\000\001\000\000\000\000\000\000\000\001' >&3
            printf '\000\000\000\022\001\007\000\000\000\000\000\000\000\001\000\000\000\000\000\000\000\002' >&3
            exit 7
            """#, under: home)
        let job = try WorkerJob(id: 1, kind: UInt8(IC_WORKER_WEB), input: Data(), executable: tool)
        XCTAssertEqual(try job.next()?.message, UInt8(IC_WORKER_HELLO))
        XCTAssertThrowsError(try job.next())
    }

    func testDisconnectedWorkerTerminatesItsToolGroup() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let ready = try SignalPipe(home)
        let tool = try script("""
            printf ready > '\(ready.path)'
            exec /bin/sleep 600
            """, under: home)
        let child = try WorkerChild.spawn(executable: workerExecutable.path, arguments: ["--worker"])
        let request = try JSONSerialization.data(withJSONObject: ["executable": tool.path, "arguments": []])
        var handle: OpaquePointer?
        XCTAssertEqual(request.withUnsafeBytes {
            ic_worker_open(child.connection.fileDescriptor, 1, UInt8(IC_WORKER_TOOLS),
                           $0.bindMemory(to: UInt8.self).baseAddress, UInt32($0.count), &handle)
        }, IC_OK)
        let worker = try XCTUnwrap(handle)
        try child.connection.close()
        defer { if handle != nil { _ = ic_worker_close(worker) } }
        try ready.wait()
        XCTAssertEqual(ic_worker_close(worker), IC_OK)
        handle = nil
        // The exit observer reaps naturally after the worker signals its own group.
        XCTAssertEqual(child.waitForExit(until: .now() + .seconds(5)), SIGKILL)
    }

    func testStagedOutputMustHaveASingleFileName() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let stage = home.appendingPathComponent("stage")
        try FileManager.default.createDirectory(at: stage, withIntermediateDirectories: false)
        let outside = home.appendingPathComponent("x")
        let inside = stage.appendingPathComponent("x")
        try Data("outside".utf8).write(to: outside)
        try Data("inside".utf8).write(to: inside)
        let target = home.appendingPathComponent("published")
        for name in ["../x", "..", "x\0extra"] {
            let data = try JSONSerialization.data(withJSONObject: ["output": name])
            let done = WorkerJob.Reply(message: UInt8(IC_WORKER_DONE), sequence: 2, data: data)
            XCTAssertThrowsError(try WorkerJob.publishStaged(done, in: stage, to: target), name)
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: target.path))
        XCTAssertEqual(try Data(contentsOf: outside), Data("outside".utf8))
        XCTAssertEqual(try Data(contentsOf: inside), Data("inside".utf8))
    }

    func testTaildropCanCancelAValidatedSend() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let input = home.appendingPathComponent("item.txt")
        try Data("item".utf8).write(to: input)
        let ready = try SignalPipe(home)
        let tool = try script("""
            if [ "$3" = --targets ]; then
              printf '192.0.2.1\tReceiver\n'
              exit
            fi
            [ "$4" = '192.0.2.1:' ] || exit 1
            printf ready > '\(ready.path)'
            exec /bin/sleep 600
            """, under: home)
        let job = try start(IC_WORKER_TOOLS, [
            "op": "taildrop", "device": "192.0.2.1\tReceiver", "cli": tool.path
        ])
        let question = try reply(job, until: IC_WORKER_QUESTION)
        XCTAssertEqual(try object(question)["question"] as? String, "finder_selection")
        try job.answer(question: question.sequence, data: JSONSerialization.data(withJSONObject: [input.path]))
        try ready.wait()
        job.cancel()
        XCTAssertEqual(try reply(job, until: IC_WORKER_ERROR).data, Data("cancelled".utf8))
    }

    func testKilledDownloadCannotPublishAndRetryStagesFreshOutput() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let destination = home.appendingPathComponent("movie.mp4")
        try Data("old".utf8).write(to: destination)
        let attempt = home.appendingPathComponent("attempt", isDirectory: true)
        let retry = home.appendingPathComponent("retry", isDirectory: true)
        for folder in [attempt, retry] {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        }
        let ready = try SignalPipe(home)
        let tool = try script("""
            if [ "$(/bin/ps -o pgid= -p $$ | /usr/bin/tr -d ' ')" != "$PPID" ]; then exit 1; fi
            while [ "$1" != --paths ]; do shift; done
            folder=$2
            printf new > "$folder/movie.mp4"
            case "$folder" in
              */attempt/*)
                printf ready > '\(ready.path)'
                exec /bin/sleep 600
                ;;
            esac
            printf 'MEDIA_FILE "%s/movie.mp4"\n' "$folder"
            """, under: home)
        func download(_ stage: URL) throws -> WorkerJob {
            try start(IC_WORKER_TOOLS, [
                "op": "download", "kind": "video", "url": "https://example.org/movie",
                "stage": stage.path, "tools": ["yt-dlp": tool.path, "ffmpeg": tool.path]
            ])
        }
        let killed = try download(attempt)
        try ready.wait()
        killed.terminate()
        XCTAssertThrowsError(try reply(killed, until: IC_WORKER_DONE))
        XCTAssertEqual(try Data(contentsOf: destination), Data("old".utf8))

        let retryJob = try download(retry)
        let done = try reply(retryJob, until: IC_WORKER_DONE)
        let output = try XCTUnwrap(object(done)["output"] as? String)
        XCTAssertEqual(output, "movie.mp4")
        XCTAssertEqual(try Data(contentsOf: retry.appendingPathComponent(output)), Data("new".utf8))
        XCTAssertThrowsError(try WorkerJob.publishStaged(done, in: retry, to: destination))
        XCTAssertEqual(try Data(contentsOf: destination), Data("old".utf8))
        let alternate = home.appendingPathComponent("movie (2).mp4")
        try WorkerJob.publishStaged(done, in: retry, to: alternate)
        XCTAssertEqual(try Data(contentsOf: alternate), Data("new".utf8))
    }

    func testTorrentHandoffWorksWithoutTheLauncher() throws {
        let magnet = "magnet:?xt=urn:btih:0123456789012345678901234567890123456789&dn=Example"
        let job = try start(IC_WORKER_WEB, ["op": "torrent", "input": magnet])
        let done = try object(reply(job, until: IC_WORKER_DONE))
        XCTAssertEqual(done["magnet"] as? String, magnet)
        XCTAssertEqual(done["name"] as? String, "Example")
        XCTAssertNil(try job.next())
    }

    func testTorrentHandoffStagesLocalMetadataOutsideTheFrame() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let source = home.appendingPathComponent("source.torrent")
        let fixture = Data("d4:infod4:name5:a.txt6:lengthi5eee".utf8)
        try fixture.write(to: source)
        let stage = home.appendingPathComponent("stage")
        try FileManager.default.createDirectory(at: stage, withIntermediateDirectories: false)
        let job = try start(IC_WORKER_WEB, ["op": "torrent", "input": source.path, "stage": stage.path])
        let done = try object(reply(job, until: IC_WORKER_DONE))
        XCTAssertEqual(done["name"] as? String, "a.txt")
        let output = try XCTUnwrap(done["output"] as? String)
        XCTAssertEqual(try Data(contentsOf: stage.appendingPathComponent(output)), fixture)
        let dirty = try start(IC_WORKER_WEB, ["op": "torrent", "input": source.path, "stage": stage.path])
        let error = try reply(dirty, until: IC_WORKER_ERROR)
        XCTAssertEqual(String(decoding: error.data, as: UTF8.self), "expected fresh staging directory")
        XCTAssertEqual(try Data(contentsOf: stage.appendingPathComponent(output)), fixture)
    }

    func testTorrentRejectsSymlinkToAnEmptyStagingDirectory() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let source = home.appendingPathComponent("source.torrent")
        try Data("d4:infod4:name5:a.txt6:lengthi5eee".utf8).write(to: source)
        let realStage = home.appendingPathComponent("real-stage")
        let link = home.appendingPathComponent("linked-stage")
        try FileManager.default.createDirectory(at: realStage, withIntermediateDirectories: false)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: realStage)
        let job = try start(IC_WORKER_WEB, ["op": "torrent", "input": source.path, "stage": link.path])
        let error = try reply(job, until: IC_WORKER_ERROR)
        XCTAssertEqual(String(decoding: error.data, as: UTF8.self), "expected fresh staging directory")
        XCTAssertTrue(try FileManager.default.contentsOfDirectory(atPath: realStage.path).isEmpty)
    }

    func testWebWorkerStagesArticleFromTheProvider() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let stage = home.appendingPathComponent("stage")
        try FileManager.default.createDirectory(at: stage, withIntermediateDirectories: false)
        let tool = try script(#"""
            [ "$1" = hn ] || exit 1
            printf '%s' '{"ok":true,"items":[{"title":"Example","text":"Local fixture"}]}'
            """#, under: home)
        let job = try start(IC_WORKER_WEB, [
            "op": "webpage", "url": "https://news.ycombinator.com/item?id=1",
            "stage": stage.path, "tools": ["rsrc": tool.path]
        ])
        let done = try reply(job, until: IC_WORKER_DONE)
        let output = try XCTUnwrap(object(done)["output"] as? String)
        let markdown = try String(contentsOf: stage.appendingPathComponent(output), encoding: .utf8)
        XCTAssertTrue(markdown.contains("Local fixture"))
    }

    func testIndexWorkerStagesAReplacementAndKeepsTheOldSnapshot() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let (old, stage, input) = try indexFixture(in: home)
        let oldBytes = Data("ICFILES2".utf8)
        let cancelled = try start(IC_WORKER_INDEX, input)
        cancelled.terminate()
        XCTAssertEqual(try Data(contentsOf: old), oldBytes)
        let rebuilt = try start(IC_WORKER_INDEX, input)
        _ = try reply(rebuilt, until: IC_WORKER_DONE)
        XCTAssertEqual(try Data(contentsOf: stage).prefix(8), Data("ICFILES3".utf8))
        XCTAssertEqual(try Data(contentsOf: old), oldBytes)
        try WorkerJob.commitIndex(featureInput(input), to: old)
        XCTAssertEqual(try Data(contentsOf: old).prefix(8), Data("ICFILES3".utf8))
        XCTAssertFalse(FileManager.default.fileExists(atPath: stage.path))
    }

    func testIndexCancellationDuringSpawnAndCommit() throws {
        enum Phase: CaseIterable {
            case spawn, failedSpawn, commit
        }
        let executable = workerExecutable
        for phase in Phase.allCases {
            let home = try temporaryHome()
            defer { try? FileManager.default.removeItem(at: home) }
            let (destination, _, _) = try indexFixture(in: home)
            let idleWorker = try script("exec /bin/cat <&3 >/dev/null", under: home)
            let scope = home.appendingPathComponent("scope")
            let policy = WorkerIndexBuild.Policy(home: home.path, roots: [scope.path], ignores: [],
                                                 includeHidden: false)
            let entered = DispatchSemaphore(value: 0)
            let resume = DispatchSemaphore(value: 0)
            let cancelling = DispatchSemaphore(value: 0)
            let returned = DispatchGroup()
            let finished = DispatchGroup()
            let spawned = OSAllocatedUnfairLock(initialState: Optional<WorkerJob>.none)
            let pause: @Sendable () -> Void = {
                entered.signal()
                resume.wait()
            }
            let build = WorkerIndexBuild(spawn: { id, request in
                if phase != .commit { pause() }
                if phase == .failedSpawn { throw POSIXError(.EIO) }
                let job = try WorkerJob(id: id, kind: UInt8(IC_WORKER_INDEX), input: request,
                                        executable: phase == .spawn ? idleWorker : executable)
                spawned.withLock { $0 = job }
                return job
            }, commitIndex: { request, destination in
                pause()
                try WorkerJob.commitIndex(request, to: destination)
            })
            DispatchQueue.global().async(group: finished) {
                do {
                    try build.rebuild(id: 1, policy: policy, destination: destination, authorized: { true })
                    XCTAssertEqual(phase, .commit, "A build cancelled during spawn must throw")
                } catch {
                    XCTAssertTrue(phase != .commit && error is CancellationError, "\(phase): \(error)")
                }
            }
            XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
            DispatchQueue.global().async(group: returned) {
                cancelling.signal()
                build.cancel()
                if phase == .commit {
                    do {
                        XCTAssertEqual(try Data(contentsOf: destination).prefix(8), Data("ICFILES3".utf8))
                        try FileManager.default.removeItem(at: destination)
                    } catch {
                        XCTFail("Could not remove the index after cancel: \(error)")
                    }
                }
            }
            XCTAssertEqual(cancelling.wait(timeout: .now() + 2), .success)
            let expected: DispatchTimeoutResult = phase == .commit ? .timedOut : .success
            XCTAssertEqual(returned.wait(timeout: .now() + 1), expected, "Unexpected cancel timing during \(phase)")
            resume.signal()
            XCTAssertEqual(finished.wait(timeout: .now() + 3), .success)
            XCTAssertEqual(returned.wait(timeout: .now() + 1), .success)
            if phase == .commit {
                XCTAssertFalse(FileManager.default.fileExists(atPath: destination.path), "Index reappeared after cancel and delete")
            } else {
                XCTAssertEqual(try Data(contentsOf: destination).prefix(8), Data("ICFILES2".utf8))
            }
            if phase == .spawn {
                let job = try XCTUnwrap(spawned.withLock { $0 })
                XCTAssertEqual(job.waitForExit(until: .now()), SIGKILL, "The late worker must be killed and reaped")
            }
        }
    }

    func testIndexFallbackRequiresWorkerDenialAndAnAuthorizedApp() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let (old, stage, input) = try indexFixture(in: home)
        let request = try featureInput(input)
        let denied = WorkerJob.Reply(message: UInt8(IC_WORKER_ERROR), sequence: 2,
                                     data: Data("permission_denied".utf8))
        let crash = WorkerJob.Reply(message: UInt8(IC_WORKER_ERROR), sequence: 2,
                                    data: Data("helper failed".utf8))
        let build = WorkerIndexBuild()
        XCTAssertThrowsError(try build.recover(denied, request: request, to: old, authorized: { false }))
        XCTAssertThrowsError(try build.recover(crash, request: request, to: old, authorized: { true }))
        XCTAssertEqual(try Data(contentsOf: old), Data("ICFILES2".utf8))
        XCTAssertFalse(FileManager.default.fileExists(atPath: stage.path))
        let cancelled = WorkerIndexBuild()
        cancelled.cancel()
        let cancelledReply = WorkerJob.Reply(message: UInt8(IC_WORKER_ERROR), sequence: 2,
                                             data: Data("cancelled".utf8))
        for reply in [denied, cancelledReply] {
            XCTAssertThrowsError(try cancelled.recover(reply, request: request, to: old, authorized: { true })) {
                XCTAssertTrue($0 is CancellationError)
            }
        }
        XCTAssertEqual(try Data(contentsOf: old), Data("ICFILES2".utf8))
        XCTAssertFalse(FileManager.default.fileExists(atPath: stage.path))
        let interrupted = WorkerIndexBuild()
        var authorizationChecks = 0
        XCTAssertThrowsError(try interrupted.recover(denied, request: request, to: old, authorized: {
            authorizationChecks += 1
            if authorizationChecks == 2 { interrupted.cancel() }
            return true
        })) {
            XCTAssertTrue($0 is CancellationError)
        }
        XCTAssertEqual(try Data(contentsOf: old), Data("ICFILES2".utf8))
        try build.recover(denied, request: request, to: old, authorized: { true })
        XCTAssertEqual(try Data(contentsOf: old).prefix(8), Data("ICFILES3".utf8))
    }

    func testCancelledFallbackDoesNotWriteTheStagedIndex() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let (old, stage, input) = try indexFixture(in: home)
        let marker = Data("untouched staging".utf8)
        try marker.write(to: stage)
        let request = try featureInput(input)
        let denied = WorkerJob.Reply(message: UInt8(IC_WORKER_ERROR), sequence: 2,
                                     data: Data("permission_denied".utf8))
        let build = WorkerIndexBuild()
        XCTAssertThrowsError(try build.recover(denied, request: request, to: old, authorized: {
            build.cancel()
            return true
        })) {
            XCTAssertTrue($0 is CancellationError)
        }
        XCTAssertEqual(try Data(contentsOf: stage), marker)
        XCTAssertEqual(try Data(contentsOf: old), Data("ICFILES2".utf8))
    }

    private func indexFixture(in home: URL) throws -> (URL, URL, [String: Any]) {
        let scope = home.appendingPathComponent("scope", isDirectory: true)
        let probe = home.appendingPathComponent("Library/Application Support/com.apple.TCC/TCC.db")
        for folder in [scope, probe.deletingLastPathComponent()] {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        }
        try Data().write(to: probe)
        try Data().write(to: scope.appendingPathComponent("sample.txt"))
        let old = home.appendingPathComponent("index.bin")
        let stage = home.appendingPathComponent("attempt.bin")
        try Data("ICFILES2".utf8).write(to: old)
        let input: [String: Any] = [
            "op": "snapshot", "stage": stage.path,
            "policy": ["home": home.path, "roots": [scope.path], "ignores": [], "include_hidden": false]
        ]
        return (old, stage, input)
    }

    private func featureInput(_ request: [String: Any]) throws -> Data {
        Data("ICJ1\n".utf8) + (try JSONSerialization.data(withJSONObject: request))
    }

    private var workerExecutable: URL {
        Bundle(for: Self.self).bundleURL.deletingLastPathComponent()
            .appendingPathComponent("Islandcast.app/Contents/MacOS/islandcast")
    }

    private func start(_ kind: Int32, _ request: [String: Any]) throws -> WorkerJob {
        try WorkerJob(id: 1, kind: UInt8(kind), input: featureInput(request), executable: workerExecutable)
    }

    private func reply(_ job: WorkerJob, until wanted: Int32) throws -> WorkerJob.Reply {
        while let reply = try job.next() {
            if reply.message == wanted { return reply }
            if reply.message == IC_WORKER_DONE || reply.message == IC_WORKER_ERROR {
                XCTFail("Unexpected reply \(reply.message): \(String(decoding: reply.data, as: UTF8.self))")
                break
            }
        }
        throw POSIXError(.EPROTO)
    }

    private func object(_ reply: WorkerJob.Reply) throws -> [String: Any] {
        try XCTUnwrap(JSONSerialization.jsonObject(with: reply.data) as? [String: Any])
    }

    private func script(_ commands: String, under home: URL) throws -> URL {
        let path = home.appendingPathComponent("fake-tool")
        try Data(("#!/bin/sh\n" + commands + "\n").utf8).write(to: path)
        XCTAssertEqual(chmod(path.path, 0o700), 0)
        return path
    }

    private final class SignalPipe {
        let path: String
        let fd: Int32

        init(_ home: URL, name: String = "ready") throws {
            path = home.appendingPathComponent(name).path
            guard mkfifo(path, 0o600) == 0 else { throw POSIXError(.EIO) }
            fd = open(path, O_RDWR | O_CLOEXEC)
            guard fd >= 0 else { throw POSIXError(.EIO) }
        }

        func wait() throws {
            var readiness = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
            guard poll(&readiness, 1, 2_000) == 1 else { throw POSIXError(.ETIMEDOUT) }
        }

        deinit { close(fd) }
    }

    private func temporaryHome() throws -> URL {
        var path = Array("/tmp/islandcast-test.XXXXXX".utf8CString)
        let name = path.withUnsafeMutableBufferPointer {
            mkdtemp($0.baseAddress!).map { String(cString: $0) }
        }
        return URL(fileURLWithPath: try XCTUnwrap(name), isDirectory: true)
    }

    private func listen(at path: String) throws -> Int32 {
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let name = path.utf8CString
        let capacity = MemoryLayout.size(ofValue: address.sun_path)
        guard name.count <= capacity else { throw POSIXError(.ENAMETOOLONG) }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: name.withUnsafeBytes { Array($0) }) }
        let length = MemoryLayout<sockaddr_un>.size - capacity + name.count
        address.sun_len = UInt8(length)

        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw POSIXError(.EIO) }
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(fd, $0, socklen_t(length))
            }
        }
        guard bound == 0, Darwin.listen(fd, 1) == 0 else {
            close(fd)
            throw POSIXError(.EIO)
        }
        return fd
    }

    private func run(_ arguments: [String], home: URL) throws -> (Process, Pipe, DispatchSemaphore) {
        let process = Process()
        process.executableURL = Bundle(for: Self.self).bundleURL.deletingLastPathComponent()
            .appendingPathComponent("Islandcast.app/Contents/MacOS/islandcast")
        process.arguments = arguments
        process.environment = ["HOME": home.path]
        let errors = Pipe()
        process.standardError = errors
        let finished = DispatchSemaphore(value: 0)
        process.terminationHandler = { _ in finished.signal() }
        try process.run()
        return (process, errors, finished)
    }

    private func finish(_ child: (Process, Pipe, DispatchSemaphore)) -> (Int32, String) {
        if child.2.wait(timeout: .now() + .seconds(5)) == .timedOut {
            if child.0.isRunning { child.0.terminate() }
            XCTFail("The command did not exit")
        }
        child.0.waitUntilExit()
        let bytes = child.1.fileHandleForReading.readDataToEndOfFile()
        return (child.0.terminationStatus, String(decoding: bytes, as: UTF8.self))
    }
}
