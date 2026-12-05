//! The System page's readings on Linux: `/proc/stat`, `/proc/meminfo`, `/proc/net/dev`,
//! `/proc/<pid>/stat`, `/proc/self/mounts` and `statvfs`. Each is read once per call, only
//! while the page asks; rates and the top list come from `islandcast_core::system_monitor`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use islandcast_core::system_monitor::{
    CpuTicks, DiskReading, MemoryPressure, MemoryReading, NetworkCounters, ProcessReading,
};

/// The kernel's CPU ticks summed over all cores, from the `cpu` line. Interrupt and steal time
/// count as system time and I/O wait as idle, as `top` counts them. The kernel's 64-bit
/// counters are cut to core's wrapping 32-bit ones.
pub fn parse_cpu(stat: &str) -> Option<CpuTicks> {
    let line = stat.lines().find(|line| line.starts_with("cpu "))?;
    let fields: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let field = |index: usize| fields.get(index).copied().unwrap_or(0);
    if fields.len() < 4 {
        return None;
    }
    let ticks = |value: u64| value as u32;
    Some(CpuTicks {
        user: ticks(field(0)),
        nice: ticks(field(1)),
        system: ticks(
            field(2)
                .wrapping_add(field(5))
                .wrapping_add(field(6))
                .wrapping_add(field(7)),
        ),
        idle: ticks(field(3).wrapping_add(field(4))),
    })
}

/// Used memory is `MemTotal` minus `MemAvailable`, which the kernel estimates as what can be
/// handed out without swapping. Linux has no pressure level like macOS, so it stays `Normal`.
pub fn parse_meminfo(meminfo: &str) -> Option<MemoryReading> {
    let kilobytes = |key: &str| -> Option<u64> {
        meminfo.lines().find_map(|line| {
            let rest = line.strip_prefix(key)?.strip_prefix(':')?;
            rest.split_whitespace().next()?.parse::<u64>().ok()
        })
    };
    let total = kilobytes("MemTotal")?.checked_mul(1024)?;
    let available = kilobytes("MemAvailable")?.checked_mul(1024)?;
    Some(MemoryReading {
        used: total.saturating_sub(available),
        total,
        pressure: MemoryPressure::Normal,
    })
}

/// Bytes received and sent since boot by every interface except `lo`.
pub fn parse_net_dev(dev: &str) -> NetworkCounters {
    let mut counters = NetworkCounters::default();
    for line in dev.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if name.trim() == "lo" {
            continue;
        }
        let fields: Vec<u64> = rest
            .split_whitespace()
            .map_while(|field| field.parse().ok())
            .collect();
        if let (Some(received), Some(sent)) = (fields.first(), fields.get(8)) {
            counters.received = counters.received.saturating_add(*received);
            counters.sent = counters.sent.saturating_add(*sent);
        }
    }
    counters
}

/// One `/proc/<pid>/stat` line. The name sits in the outermost parentheses and may hold
/// spaces and parentheses itself. CPU time is user plus system ticks; the footprint is the
/// resident set.
pub fn parse_pid_stat(stat: &str, ticks_per_second: u64, page_size: u64) -> Option<ProcessReading> {
    let (pid, rest) = stat.split_once(" (")?;
    let (name, rest) = rest.rsplit_once(") ")?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let number = |index: usize| fields.get(index)?.parse::<u64>().ok();
    let ticks = number(11)?.checked_add(number(12)?)?;
    if ticks_per_second == 0 {
        return None;
    }
    Some(ProcessReading {
        pid: pid.trim().parse().ok()?,
        name: name.to_owned(),
        cpu_time: Duration::new(
            ticks / ticks_per_second,
            (u128::from(ticks % ticks_per_second) * 1_000_000_000 / u128::from(ticks_per_second))
                as u32,
        ),
        footprint: number(21)?.saturating_mul(page_size),
    })
}

/// A mounted filesystem backed by a block device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub device: String,
    pub path: String,
    pub fstype: String,
}

/// The block-device lines of `/proc/self/mounts`, with the kernel's octal escapes (`\040` for
/// a space) undone.
pub fn parse_mounts(mounts: &str) -> Vec<Mount> {
    mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let (device, path, fstype) = (fields.next()?, fields.next()?, fields.next()?);
            device.starts_with("/dev/").then(|| Mount {
                device: unescape(device),
                path: unescape(path),
                fstype: fstype.to_owned(),
            })
        })
        .collect()
}

fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let octal = bytes.get(index + 1..index + 4).and_then(|digits| {
            digits
                .iter()
                .all(|digit| (b'0'..=b'7').contains(digit))
                .then(|| u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok())
                .flatten()
        });
        match (bytes[index], octal) {
            (b'\\', Some(byte)) => {
                out.push(byte);
                index += 4;
            }
            (byte, _) => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Space on the filesystem holding `path`. Free space is what an unprivileged user may use.
///
/// # Errors
///
/// `statvfs` fails, for example for a missing path.
pub fn disk(path: &Path) -> io::Result<DiskReading> {
    let stat = rustix::fs::statvfs(path)?;
    Ok(DiskReading {
        total: stat.f_blocks.saturating_mul(stat.f_frsize),
        free: stat.f_bavail.saturating_mul(stat.f_frsize),
    })
}

/// A `/proc` folder and the units its counters use.
#[derive(Clone, Debug)]
pub struct Proc {
    root: PathBuf,
    ticks_per_second: u64,
    page_size: u64,
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("unreadable {what}"))
}

impl Proc {
    /// The running system's `/proc`.
    pub fn system() -> Self {
        Self::at(
            Path::new("/proc"),
            rustix::param::clock_ticks_per_second(),
            rustix::param::page_size() as u64,
        )
    }

    pub fn at(root: &Path, ticks_per_second: u64, page_size: u64) -> Self {
        Self {
            root: root.to_owned(),
            ticks_per_second,
            page_size,
        }
    }

    fn read(&self, name: &str) -> io::Result<String> {
        fs::read_to_string(self.root.join(name))
    }

    /// # Errors
    ///
    /// `stat` is missing or has no `cpu` line.
    pub fn cpu(&self) -> io::Result<CpuTicks> {
        parse_cpu(&self.read("stat")?).ok_or_else(|| invalid("stat"))
    }

    /// # Errors
    ///
    /// `meminfo` is missing or lacks `MemTotal` or `MemAvailable`.
    pub fn memory(&self) -> io::Result<MemoryReading> {
        parse_meminfo(&self.read("meminfo")?).ok_or_else(|| invalid("meminfo"))
    }

    /// # Errors
    ///
    /// `net/dev` is missing.
    pub fn network(&self) -> io::Result<NetworkCounters> {
        Ok(parse_net_dev(&self.read("net/dev")?))
    }

    /// # Errors
    ///
    /// `self/mounts`, or `mounts` where that is absent, is missing.
    pub fn mounts(&self) -> io::Result<Vec<Mount>> {
        let text = self.read("self/mounts").or_else(|_| self.read("mounts"))?;
        Ok(parse_mounts(&text))
    }

    /// Every process whose `stat` could be read. A process that exits during the scan is
    /// skipped.
    ///
    /// # Errors
    ///
    /// The folder cannot be listed.
    pub fn processes(&self) -> io::Result<Vec<ProcessReading>> {
        let mut processes = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
                continue;
            };
            processes.extend(parse_pid_stat(&stat, self.ticks_per_second, self.page_size));
        }
        Ok(processes)
    }
}

#[cfg(test)]
mod tests;
