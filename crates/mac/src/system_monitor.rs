//! Reads what the System page shows, and ejects one volume. Every call here is a read of
//! kernel counters with no state of its own; `islandcast_core::system_monitor` turns the reads
//! into rates and warnings. Safe to call off the main thread.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::mem::{self, size_of};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use islandcast_core::system_monitor::{
    CpuTicks, DiskReading, EjectOutcome, MemoryPressure, MemoryReading, NetworkCounters,
    ProcessReading, Sample, Volume,
};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};

use crate::system_actions::{mounted_volume_exists, mounted_volumes, volume_flags};

/// `kern.memorystatus_vm_pressure_level` values, from `sys/kern_memorystatus.h`.
const PRESSURE_WARNING: c_int = 2;
const PRESSURE_CRITICAL: c_int = 4;
/// `proc_listpidspath` arguments, from `libproc.h` and `sys/proc_info.h`.
const PROC_ALL_PIDS: u32 = 1;
const PROC_LISTPIDSPATH_PATH_IS_VOLUME: u32 = 1;
/// Room for a process name, `2 * MAXCOMLEN` plus the terminator and spare.
const NAME_BUFFER: usize = 256;

unsafe extern "C" {
    fn proc_listpidspath(
        kind: u32,
        typeinfo: u32,
        path: *const c_char,
        pathflags: u32,
        buffer: *mut c_void,
        buffersize: c_int,
    ) -> c_int;
}

/// Reads everything once. Takes a few milliseconds, most of it walking the processes.
pub fn sample() -> Sample {
    Sample {
        at: Instant::now(),
        cpu: cpu(),
        memory: memory(),
        disk: startup_disk(),
        network: network(),
        processes: processes(),
        volumes: volumes(),
    }
}

/// Unmounts and ejects the device that holds the volume at `path`. Blocks until macOS answers.
pub fn eject(path: &str) -> EjectOutcome {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    match NSWorkspace::sharedWorkspace().unmountAndEjectDeviceAtURL_error(&url) {
        Ok(()) => EjectOutcome::Ejected,
        // An eject that errors yet leaves no mount behind still took the volume offline.
        Err(_) if !mounted_volume_exists(&url) => EjectOutcome::Ejected,
        Err(_) => EjectOutcome::Busy(holder(path)),
    }
}

/// The host port, asked for once: every `mach_host_self` call adds a send right.
fn host() -> libc::mach_port_t {
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    // SAFETY: takes no arguments and returns the caller's host port.
    *HOST.get_or_init(|| unsafe { mach2::mach_init::mach_host_self() })
}

fn cpu() -> Option<CpuTicks> {
    // SAFETY: a plain array of integers, valid when zeroed.
    let mut info: libc::host_cpu_load_info = unsafe { mem::zeroed() };
    let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
    // SAFETY: `info` has room for `count` integers, the size this flavour fills.
    let status = unsafe {
        libc::host_statistics(
            host(),
            libc::HOST_CPU_LOAD_INFO,
            (&raw mut info).cast(),
            &raw mut count,
        )
    };
    if status != libc::KERN_SUCCESS {
        return None;
    }
    let ticks = info.cpu_ticks;
    Some(CpuTicks {
        user: ticks[libc::CPU_STATE_USER as usize],
        system: ticks[libc::CPU_STATE_SYSTEM as usize],
        idle: ticks[libc::CPU_STATE_IDLE as usize],
        nice: ticks[libc::CPU_STATE_NICE as usize],
    })
}

/// A fixed-size sysctl value by name.
fn sysctl<T: Copy + Default>(name: &CStr) -> Option<T> {
    let mut value = T::default();
    let mut size = size_of::<T>();
    // SAFETY: `value` has `size` writable bytes and the name is NUL-terminated.
    let status = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&raw mut value).cast(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && size == size_of::<T>()).then_some(value)
}

/// "Memory Used" as Activity Monitor counts it: app memory, wired and compressed.
fn memory() -> MemoryReading {
    let total = sysctl::<u64>(c"hw.memsize").unwrap_or(0);
    let pressure = match sysctl::<c_int>(c"kern.memorystatus_vm_pressure_level") {
        Some(PRESSURE_CRITICAL) => MemoryPressure::Critical,
        Some(PRESSURE_WARNING) => MemoryPressure::Warning,
        _ => MemoryPressure::Normal,
    };
    // SAFETY: plain integers, valid when zeroed.
    let mut stats: libc::vm_statistics64 = unsafe { mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    // SAFETY: `stats` has room for `count` integers; the kernel fills no more than that.
    let status = unsafe {
        libc::host_statistics64(
            host(),
            libc::HOST_VM_INFO64,
            (&raw mut stats).cast(),
            &raw mut count,
        )
    };
    // SAFETY: returns a constant.
    let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(0);
    let used = if status == libc::KERN_SUCCESS {
        let pages = u64::from(stats.internal_page_count)
            .saturating_sub(u64::from(stats.purgeable_count))
            + u64::from(stats.wire_count)
            + u64::from(stats.compressor_page_count);
        pages * page
    } else {
        0
    };
    MemoryReading {
        used: used.min(total),
        total,
        pressure,
    }
}

/// The startup disk's container: its size and the space left for new files.
fn startup_disk() -> Option<DiskReading> {
    // SAFETY: plain integers and byte arrays, valid when zeroed.
    let mut stats: libc::statfs = unsafe { mem::zeroed() };
    // SAFETY: the path is NUL-terminated and `stats` is writable.
    if unsafe { libc::statfs(c"/".as_ptr(), &raw mut stats) } != 0 {
        return None;
    }
    let block = u64::from(stats.f_bsize);
    Some(DiskReading {
        total: stats.f_blocks.saturating_mul(block),
        free: stats.f_bavail.saturating_mul(block),
    })
}

/// Bytes through every interface but loopback, from the routing table's 64-bit counters.
/// `None` when the table cannot be read, so a failure never reads as counters at zero.
fn network() -> Option<NetworkCounters> {
    let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
    let mut size = 0;
    // SAFETY: asks only for the size; no buffer is written.
    let sized = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            6,
            std::ptr::null_mut(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if sized != 0 || size == 0 {
        return None;
    }
    // Room for interfaces that appear between the two calls.
    size += size / 4;
    let mut buffer = vec![0_u8; size];
    // SAFETY: `buffer` has `size` writable bytes; the kernel writes no more and updates `size`.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            6,
            buffer.as_mut_ptr().cast(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return None;
    }
    buffer.truncate(size);
    let mut counters = NetworkCounters::default();
    let mut offset = 0;
    // Each message starts with its length (u16) and, at byte 3, its type.
    while offset + 4 <= buffer.len() {
        let length = usize::from(u16::from_ne_bytes([buffer[offset], buffer[offset + 1]]));
        if length == 0 || offset + length > buffer.len() {
            break;
        }
        if c_int::from(buffer[offset + 3]) == libc::RTM_IFINFO2
            && length >= size_of::<libc::if_msghdr2>()
        {
            // SAFETY: the message holds a whole `if_msghdr2`, read unaligned from the bytes.
            let message: libc::if_msghdr2 =
                unsafe { std::ptr::read_unaligned(buffer[offset..].as_ptr().cast()) };
            let flags = message.ifm_flags;
            if flags & libc::IFF_LOOPBACK == 0 {
                let data = message.ifm_data;
                counters.received = counters.received.wrapping_add(data.ifi_ibytes);
                counters.sent = counters.sent.wrapping_add(data.ifi_obytes);
            }
        }
        offset += length;
    }
    Some(counters)
}

/// Mach time units per nanosecond, as a ratio.
fn timebase() -> (u64, u64) {
    static TIMEBASE: OnceLock<(u64, u64)> = OnceLock::new();
    *TIMEBASE.get_or_init(|| {
        let mut info = mach2::mach_time::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: `info` is writable.
        let status = unsafe { mach2::mach_time::mach_timebase_info(&raw mut info) };
        if status != 0 || info.denom == 0 {
            (1, 1)
        } else {
            (u64::from(info.numer), u64::from(info.denom))
        }
    })
}

/// The processes this user may read: CPU time and memory footprint each.
fn processes() -> Vec<ProcessReading> {
    // SAFETY: a null buffer asks only for the count.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    // Room for processes started between the two calls.
    let mut pids = vec![0 as libc::pid_t; count + 64];
    let bytes = c_int::try_from(pids.len() * size_of::<libc::pid_t>()).unwrap_or(c_int::MAX);
    // SAFETY: `pids` has `bytes` writable bytes.
    let listed = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    let Ok(listed) = usize::try_from(listed) else {
        return Vec::new();
    };
    pids.truncate(listed.min(pids.len()));
    let (numer, denom) = timebase();
    pids.into_iter()
        .filter(|&pid| pid > 0)
        .filter_map(|pid| {
            // SAFETY: plain integers, valid when zeroed.
            let mut usage: libc::rusage_info_v2 = unsafe { mem::zeroed() };
            // SAFETY: `usage` is the V2 record the flavour asks for.
            let status = unsafe {
                libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut usage).cast())
            };
            if status != 0 {
                return None;
            }
            let ticks = u128::from(usage.ri_user_time) + u128::from(usage.ri_system_time);
            let nanos = ticks * u128::from(numer) / u128::from(denom);
            Some(ProcessReading {
                pid,
                name: process_name(pid)?,
                cpu_time: Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX)),
                footprint: usage.ri_phys_footprint,
            })
        })
        .collect()
}

fn process_name(pid: libc::pid_t) -> Option<String> {
    let mut buffer = [0_u8; NAME_BUFFER];
    // SAFETY: `buffer` has `NAME_BUFFER` writable bytes.
    let length = unsafe { libc::proc_name(pid, buffer.as_mut_ptr().cast(), NAME_BUFFER as u32) };
    let length = usize::try_from(length).ok().filter(|&length| length > 0)?;
    Some(String::from_utf8_lossy(&buffer[..length.min(NAME_BUFFER)]).into_owned())
}

fn volumes() -> Vec<Volume> {
    mounted_volumes()
        .iter()
        .filter_map(|url| {
            Some(Volume {
                path: url.path()?.to_string(),
                name: url.lastPathComponent()?.to_string(),
                flags: volume_flags(url)?,
            })
        })
        .collect()
}

/// The name of a process, other than Islandcast, with a file open on the volume.
fn holder(path: &str) -> Option<String> {
    let path = CString::new(path).ok()?;
    let mut pids = [0 as libc::pid_t; 64];
    let bytes = c_int::try_from(size_of_val(&pids)).unwrap_or(c_int::MAX);
    // SAFETY: the path is NUL-terminated and `pids` has `bytes` writable bytes.
    let written = unsafe {
        proc_listpidspath(
            PROC_ALL_PIDS,
            0,
            path.as_ptr(),
            PROC_LISTPIDSPATH_PATH_IS_VOLUME,
            pids.as_mut_ptr().cast(),
            bytes,
        )
    };
    let count = usize::try_from(written).ok()? / size_of::<libc::pid_t>();
    let own = libc::pid_t::try_from(std::process::id()).ok()?;
    pids[..count.min(pids.len())]
        .iter()
        .filter(|&&pid| pid > 0 && pid != own)
        .find_map(|&pid| process_name(pid))
}
