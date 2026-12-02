import CIslandcast
import Foundation

@MainActor
final class NativeCore {
    private(set) var handle: OpaquePointer?

    func open(dataRoot: [UInt8]? = nil) -> Bool {
        var version: UInt32 = 0
        guard ic_abi_version(&version) == IC_OK, version == IC_ABI_VERSION else { return false }
        handle = Self.openHandle(dataRoot)
        return handle != nil
    }

    func close() {
        if let handle { _ = ic_core_close(handle) }
        handle = nil
    }

    func update<T: Decodable>(_ input: [String: Any], as type: T.Type = T.self) -> T? {
        guard let data = response(input) else { return nil }
        return try? JSONDecoder().decode(type, from: data)
    }

    func response(_ input: [String: Any]) -> Data? {
        guard let handle else { return nil }
        return Self.response(handle, input)
    }

    nonisolated static func readClipboardPreference() -> Bool {
        guard let handle = openHandle() else { return false }
        defer { _ = ic_core_close(handle) }
        guard let reply = response(handle, ["kind": "clipboard_preference"]) else { return false }
        return (try? JSONDecoder().decode(Bool.self, from: reply)) ?? false
    }

    nonisolated static func openHandle(_ dataRoot: [UInt8]? = nil) -> OpaquePointer? {
        let root = dataRoot ?? homePath("Library/Application Support/Islandcast") ?? []
        var handle: OpaquePointer?
        let status = root.withUnsafeBufferPointer {
            ic_core_open($0.baseAddress, UInt32($0.count), &handle)
        }
        return status == IC_OK ? handle : nil
    }

    nonisolated static func encode(_ input: [String: Any]) -> Data? {
        var request = input
        request["version"] = IC_NATIVE_SCHEMA_VERSION
        return try? JSONSerialization.data(withJSONObject: request)
    }

    nonisolated private static func response(_ handle: OpaquePointer, _ input: [String: Any]) -> Data? {
        encode(input).flatMap { response(handle, request: $0) }
    }

    nonisolated static func response(_ handle: OpaquePointer, request data: Data) -> Data? {
        guard data.count <= IC_MAX_FRAME_BYTES, let length = UInt32(exactly: data.count) else { return nil }
        var result = ic_buf()
        let status = data.withUnsafeBytes {
            ic_native_update(handle, $0.bindMemory(to: UInt8.self).baseAddress, length, &result)
        }
        defer { _ = ic_buf_free(result) }
        guard status == IC_OK, let bytes = result.data else { return nil }
        return Data(bytes: bytes, count: Int(result.len))
    }

    static var monotonicMilliseconds: UInt64 {
        clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) / 1_000_000
    }
}
