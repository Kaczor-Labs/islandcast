import AppKit
import Darwin

enum SystemReadings {
    struct ProcessRow: Encodable {
        let pid: Int32
        let name: String
        let cpu_ns: UInt64
        let footprint: UInt64
    }

    struct Volume: Encodable {
        let path: String
        let name: String
        let ejectable: Bool?
        let `internal`: Bool?
        let local: Bool?
    }

    struct Sample: Encodable {
        let cpu: [UInt32]?
        let used: UInt64
        let total: UInt64
        let pressure: UInt8
        let disk: [UInt64]?
        let network: [UInt64]?
        let processes: [ProcessRow]
        let volumes: [Volume]
    }

    static func sample() -> Sample {
        let host = mach_host_self()
        defer { mach_port_deallocate(mach_task_self_, host) }
        let total = ProcessInfo.processInfo.physicalMemory
        let pressure = UInt8(clamping: sysctlValue("kern.memorystatus_vm_pressure_level", initial: Int32(0)))
        return Sample(cpu: cpu(host), used: min(total, memory(host)), total: total, pressure: pressure,
                      disk: disk(), network: network(), processes: processes(), volumes: volumes())
    }

    private static func cpu(_ host: mach_port_t) -> [UInt32]? {
        var ticks = host_cpu_load_info()
        var count = mach_msg_type_number_t(MemoryLayout.size(ofValue: ticks) / MemoryLayout<integer_t>.size)
        let status = withUnsafeMutablePointer(to: &ticks) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                host_statistics(host, HOST_CPU_LOAD_INFO, $0, &count)
            }
        }
        let (user, system, idle, nice) = ticks.cpu_ticks
        return status == KERN_SUCCESS ? [user, system, idle, nice] : nil
    }

    private static func memory(_ host: mach_port_t) -> UInt64 {
        var stats = vm_statistics64()
        var count = mach_msg_type_number_t(MemoryLayout.size(ofValue: stats) / MemoryLayout<integer_t>.size)
        let status = withUnsafeMutablePointer(to: &stats) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                host_statistics64(host, HOST_VM_INFO64, $0, &count)
            }
        }
        guard status == KERN_SUCCESS else { return 0 }
        let app = stats.internal_page_count - min(stats.purgeable_count, stats.internal_page_count)
        return (UInt64(app) + UInt64(stats.wire_count) + UInt64(stats.compressor_page_count)) * UInt64(getpagesize())
    }

    private static func sysctlValue<T>(_ name: String, initial: T) -> T {
        var value = initial
        var size = MemoryLayout<T>.size
        let status = withUnsafeMutableBytes(of: &value) { sysctlbyname(name, $0.baseAddress, &size, nil, 0) }
        return status == 0 && size == MemoryLayout<T>.size ? value : initial
    }

    private static func disk() -> [UInt64]? {
        var stats = statfs()
        guard statfs("/", &stats) == 0 else { return nil }
        return [stats.f_blocks * UInt64(stats.f_bsize), stats.f_bavail * UInt64(stats.f_bsize)]
    }

    private static func network() -> [UInt64]? {
        var mib: [Int32] = [CTL_NET, PF_ROUTE, 0, 0, NET_RT_IFLIST2, 0]
        var size = 0
        guard sysctl(&mib, UInt32(mib.count), nil, &size, nil, 0) == 0, size > 0 else { return nil }
        size += size / 4
        var buffer = Data(count: size)
        let status = buffer.withUnsafeMutableBytes {
            sysctl(&mib, UInt32(mib.count), $0.baseAddress, &size, nil, 0)
        }
        guard status == 0, size <= buffer.count else { return nil }
        return buffer.withUnsafeBytes { bytes in
            var received: UInt64 = 0
            var sent: UInt64 = 0
            var offset = 0
            while offset + 4 <= size {
                let length = Int(bytes.loadUnaligned(fromByteOffset: offset, as: UInt16.self))
                guard length >= 4, offset + length <= size else { return nil }
                if bytes[offset + 3] == RTM_IFINFO2, length >= MemoryLayout<if_msghdr2>.size {
                    let message = bytes.loadUnaligned(fromByteOffset: offset, as: if_msghdr2.self)
                    if message.ifm_flags & IFF_LOOPBACK == 0 {
                        received &+= message.ifm_data.ifi_ibytes
                        sent &+= message.ifm_data.ifi_obytes
                    }
                }
                offset += length
            }
            return [received, sent]
        }
    }

    private static let timebase: mach_timebase_info_data_t = {
        var timebase = mach_timebase_info_data_t()
        if mach_timebase_info(&timebase) != KERN_SUCCESS || timebase.denom == 0 {
            timebase.numer = 1
            timebase.denom = 1
        }
        return timebase
    }()

    private static func processes() -> [ProcessRow] {
        let capacity = Int(proc_listallpids(nil, 0)) + 64
        guard capacity > 0 else { return [] }
        var pids = [pid_t](repeating: 0, count: capacity)
        let count = pids.withUnsafeMutableBytes { proc_listallpids($0.baseAddress, Int32(clamping: $0.count)) }
        guard count > 0 else { return [] }
        return pids.prefix(Int(count)).compactMap { pid in
            guard pid > 0 else { return nil }
            var usage = rusage_info_v2()
            let status = withUnsafeMutablePointer(to: &usage) {
                proc_pid_rusage(pid, RUSAGE_INFO_V2, UnsafeMutableRawPointer($0).assumingMemoryBound(to: rusage_info_t?.self))
            }
            guard status == 0, let name = processName(pid) else { return nil }
            let ticks = Double(usage.ri_user_time) + Double(usage.ri_system_time)
            let nanos = ticks * Double(timebase.numer) / Double(timebase.denom)
            let cpu = nanos >= Double(UInt64.max) ? UInt64.max : UInt64(nanos)
            return ProcessRow(pid: pid, name: name, cpu_ns: cpu, footprint: usage.ri_phys_footprint)
        }
    }

    private static func processName(_ pid: pid_t) -> String? {
        var name = [UInt8](repeating: 0, count: 1024)
        let length = name.withUnsafeMutableBytes { proc_name(pid, $0.baseAddress, UInt32($0.count)) }
        return length > 0 ? String(decoding: name.prefix(Int(length)).prefix(while: { $0 != 0 }), as: UTF8.self) : nil
    }

    private static func volumes() -> [Volume] {
        let keys: Set<URLResourceKey> = [.volumeIsEjectableKey, .volumeIsInternalKey, .volumeIsLocalKey]
        return (FileManager.default.mountedVolumeURLs(includingResourceValuesForKeys: Array(keys)) ?? []).compactMap { url in
            guard let values = try? url.resourceValues(forKeys: keys) else { return nil }
            return Volume(path: url.path, name: url.lastPathComponent, ejectable: values.volumeIsEjectable,
                          internal: values.volumeIsInternal, local: values.volumeIsLocal)
        }
    }

    static func eject(_ path: String) -> (ejected: Bool, holder: String?) {
        do {
            try NSWorkspace.shared.unmountAndEjectDevice(at: URL(fileURLWithPath: path))
            return (true, nil)
        } catch {
            var pids = [pid_t](repeating: 0, count: 64)
            let written = pids.withUnsafeMutableBytes {
                proc_listpidspath(UInt32(PROC_ALL_PIDS), 0, path, UInt32(PROC_LISTPIDSPATH_PATH_IS_VOLUME),
                                  $0.baseAddress, Int32($0.count))
            }
            let count = max(0, Int(written) / MemoryLayout<pid_t>.size)
            let holder = pids.prefix(count).lazy.filter { $0 > 0 && $0 != getpid() }.compactMap(processName).first
            return (false, holder)
        }
    }
}
