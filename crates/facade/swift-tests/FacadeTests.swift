import CIslandcast
import Dispatch
import Foundation
import Testing

private enum FacadeError: Error {
    case status(Int32)
    case missingOutput
}

private func check(_ status: Int32) throws {
    guard status == IC_OK else { throw FacadeError.status(status) }
}

private struct Request: Encodable {
    let version = 1
    let request_id: UInt64
    let generation_id: UInt64
    let kind = "store_health"
}

private enum StoreState: String, Decodable, Sendable {
    case ready, missing, busy, unavailable
}

private struct Storage: Decodable, Sendable {
    let clipboard: StoreState
    let downloads: StoreState
    let indexed: Bool
}

private struct Effect: Decodable, Sendable {
    let revision: UInt64
    let request_id: UInt64
    let generation_id: UInt64
    let kind: String
    let storage: Storage
}

private struct Effects: Decodable, Sendable {
    let version: UInt32
    let effects: [Effect]
}

private actor Palette {
    private nonisolated let storage = DispatchSerialQueue(label: "Islandcast storage")

    nonisolated var unownedExecutor: UnownedSerialExecutor {
        storage.asUnownedSerialExecutor()
    }

    func roundTrip() throws -> Effects {
        var handle: OpaquePointer?
        try check(ic_core_open(nil, 0, &handle))
        guard let handle else { throw FacadeError.missingOutput }
        defer { #expect(ic_core_close(handle) == IC_OK) }

        for id: UInt64 in 1...2 {
            let frame = try JSONEncoder().encode(Request(request_id: id, generation_id: 9))
            var wake: UInt8 = 0
            try frame.withUnsafeBytes { bytes in
                try check(ic_call(
                    handle, bytes.bindMemory(to: UInt8.self).baseAddress, UInt32(bytes.count), &wake
                ))
            }
            #expect(wake == (id == 1 ? 1 : 0))
        }

        var decision: UInt8 = 0
        try check(ic_chord_decide(handle, 53, 0, &decision))
        #expect(decision == IC_CHORD_CANCEL)
        try check(ic_gesture_decide(handle, 1, 0.05, 0.05, 0, 0, &decision))
        #expect(decision == IC_GESTURE_MIDDLE)

        var buffer = ic_buf()
        try check(ic_drain(handle, &buffer))
        defer { #expect(ic_buf_free(buffer) == IC_OK) }
        guard let data = buffer.data else { throw FacadeError.missingOutput }
        return try JSONDecoder().decode(Effects.self, from: Data(bytes: data, count: Int(buffer.len)))
    }
}

@MainActor
private final class StoreNotice {
    var indexingAvailable: Bool?

    func apply(_ effect: Effect, generation: UInt64) {
        guard effect.generation_id == generation else { return }
        indexingAvailable = effect.storage.indexed
    }
}

@Test @MainActor
func applyOrderedEffectsOnTheMainActor() async throws {
    var version: UInt32 = 0
    try check(ic_abi_version(&version))
    #expect(version == IC_ABI_VERSION)
    let reply = try await Palette().roundTrip()
    #expect(reply.version == 1)
    #expect(reply.effects.map(\.revision) == [1, 2])
    #expect(reply.effects.map(\.request_id) == [1, 2])
    let effect = try #require(reply.effects.last)
    #expect(effect.kind == "store_health")
    #expect(effect.storage.clipboard == .unavailable)
    #expect(effect.storage.downloads == .unavailable)
    let notice = StoreNotice()
    notice.apply(effect, generation: 10)
    #expect(notice.indexingAvailable == nil)
    notice.apply(effect, generation: 9)
    #expect(notice.indexingAvailable == false)
}

#if os(macOS)
@Test
func prepareScriptWithoutRunningIt() throws {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
    defer { try? FileManager.default.removeItem(at: directory) }
    let script = directory.appendingPathComponent("fixture")
    try "#!/bin/sh\n# @islandcast.title Fixture\n# @islandcast.mode compact\nexit 99\n"
        .write(to: script, atomically: true, encoding: .utf8)
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)

    var handle: OpaquePointer?
    try check(ic_core_open(nil, 0, &handle))
    guard let handle else { throw FacadeError.missingOutput }
    defer { #expect(ic_core_close(handle) == IC_OK) }
    func update(_ fields: [String: Any]) throws -> [String: Any] {
        let request = fields.merging([
            "version": IC_NATIVE_SCHEMA_VERSION, "kind": "system", "feature": "script_commands"
        ]) { _, required in required }
        let bytes = try JSONSerialization.data(withJSONObject: request)
        var buffer = ic_buf()
        try bytes.withUnsafeBytes {
            try check(ic_native_update(handle, $0.bindMemory(to: UInt8.self).baseAddress, UInt32($0.count), &buffer))
        }
        defer { #expect(ic_buf_free(buffer) == IC_OK) }
        guard let data = buffer.data else { throw FacadeError.missingOutput }
        let object = try JSONSerialization.jsonObject(with: Data(bytes: data, count: Int(buffer.len)))
        return try #require(object as? [String: Any])
    }

    let scanned = try update(["event": "scan", "directory": directory.path])
    let commands = try #require(scanned["commands"] as? [[String: Any]])
    let id = try #require(commands.first?["id"] as? String)
    let plan = try update(["event": "prepare", "id": id, "arguments": [:]])
    #expect(plan["program"] as? String == script.path)
    #expect(plan["mode"] as? String == "compact")
    #expect(plan["arguments"] as? [String] == [])
}
#endif
