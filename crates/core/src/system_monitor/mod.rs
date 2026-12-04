//! The System Monitor's rules: raw counters in, the System page, the Home line and the closed
//! pill's warning out. `islandcast_mac::system_monitor` reads the counters; nothing here calls
//! the system, and nothing here keeps a timer.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How often the page reads the system while it is on screen.
pub const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
/// The second read after the page opens, so rates and process CPU show without a 2 s wait.
pub const FOLLOW_UP: Duration = Duration::from_millis(500);
/// How many processes the page lists.
pub const TOP_PROCESSES: usize = 5;

const CPU_HOT: f64 = 0.90;
const CPU_COOL: f64 = 0.75;
/// How long CPU must stay at or above [`CPU_HOT`] before it counts as hot.
const CPU_HOLD: Duration = Duration::from_secs(12);
const DISK_HOT_FRACTION: f64 = 0.10;
const DISK_HOT_FREE: u64 = 20 * GB;
const DISK_COOL_FRACTION: f64 = 0.12;
const DISK_COOL_FREE: u64 = 24 * GB;
/// A disk smaller than this is never called full: its percentages say little.
const DISK_SMALLEST: u64 = 10 * GB;

const KB: u64 = 1_000;
const MB: u64 = 1_000_000;
const GB: u64 = 1_000_000_000;
const TB: u64 = 1_000_000_000_000;
const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// The kernel's CPU tick counters summed over all cores. They are 32-bit and wrap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTicks {
    pub user: u32,
    pub system: u32,
    pub idle: u32,
    pub nice: u32,
}

/// The kernel's memory pressure level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoryPressure {
    #[default]
    Normal,
    Warning,
    Critical,
}

/// Memory in bytes, counted as Activity Monitor's "Memory Used".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryReading {
    pub used: u64,
    pub total: u64,
    pub pressure: MemoryPressure,
}

/// The startup disk in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskReading {
    pub total: u64,
    pub free: u64,
}

impl DiskReading {
    pub fn used(self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    fn free_fraction(self) -> f64 {
        if self.total == 0 {
            return 1.0;
        }
        self.free as f64 / self.total as f64
    }
}

/// Bytes received and sent by every interface except loopback, since boot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkCounters {
    pub received: u64,
    pub sent: u64,
}

/// Bytes per second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetworkRate {
    pub down: u64,
    pub up: u64,
}

/// One process: its total CPU time so far and its memory footprint in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessReading {
    pub pid: i32,
    pub name: String,
    pub cpu_time: Duration,
    pub footprint: u64,
}

/// A process the page lists. `cpu` is the share of one core: 1.0 is 100%.
#[derive(Clone, Debug, PartialEq)]
pub struct TopProcess {
    pub pid: i32,
    pub name: String,
    pub cpu: f64,
    pub footprint: u64,
}

/// What macOS says about a mounted volume; `None` where it would not say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VolumeFlags {
    pub ejectable: Option<bool>,
    pub internal: Option<bool>,
    pub local: Option<bool>,
    pub root: Option<bool>,
}

impl VolumeFlags {
    /// The rule Eject All Disks follows: local, not internal, not the root, and either
    /// ejectable or external. A dock's fixed drive is external but not ejectable.
    pub fn is_ejectable(self) -> bool {
        if self.local == Some(false) || self.internal == Some(true) || self.root == Some(true) {
            return false;
        }
        self.ejectable == Some(true) || self.internal == Some(false)
    }
}

/// A mounted volume, named as Finder names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    pub path: String,
    pub name: String,
    pub flags: VolumeFlags,
}

/// The volumes Eject may take, in name order.
pub fn ejectable(mut volumes: Vec<Volume>) -> Vec<Volume> {
    volumes.retain(|volume| volume.flags.is_ejectable());
    volumes.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.path.cmp(&right.path))
    });
    volumes
}

/// Where one volume's Eject button is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum EjectState {
    #[default]
    Idle,
    Ejecting,
    Ejected,
    /// The eject failed because something holds the volume: the app's name, when known.
    Busy(Option<String>),
}

impl EjectState {
    /// The words beside the button, when there is something to say.
    pub fn label(&self) -> Option<String> {
        match self {
            Self::Idle => None,
            Self::Ejecting => Some("Ejecting…".to_owned()),
            Self::Ejected => Some("Ejected".to_owned()),
            Self::Busy(Some(holder)) => Some(format!("In use by {holder}")),
            Self::Busy(None) => Some("In use".to_owned()),
        }
    }
}

/// How an eject ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EjectOutcome {
    Ejected,
    Busy(Option<String>),
}

/// Each volume's eject, by mount path.
#[derive(Clone, Debug, Default)]
pub struct Ejections {
    states: HashMap<String, EjectState>,
}

impl Ejections {
    pub fn state(&self, path: &str) -> EjectState {
        self.states.get(path).cloned().unwrap_or_default()
    }

    /// Marks the volume as ejecting. False while an eject of it is under way or done.
    pub fn begin(&mut self, path: &str) -> bool {
        if matches!(
            self.states.get(path),
            Some(EjectState::Ejecting | EjectState::Ejected)
        ) {
            return false;
        }
        self.states.insert(path.to_owned(), EjectState::Ejecting);
        true
    }

    /// Records how an eject ended; one that is no longer awaited is dropped.
    pub fn finish(&mut self, path: &str, outcome: EjectOutcome) {
        let Some(state) = self.states.get_mut(path) else {
            return;
        };
        if *state != EjectState::Ejecting {
            return;
        }
        *state = match outcome {
            EjectOutcome::Ejected => EjectState::Ejected,
            EjectOutcome::Busy(holder) => EjectState::Busy(holder),
        };
    }

    /// Forgets volumes that are no longer mounted.
    pub fn retain_mounted(&mut self, volumes: &[Volume]) {
        self.states
            .retain(|path, _| volumes.iter().any(|volume| &volume.path == path));
    }

    pub fn clear(&mut self) {
        self.states.clear();
    }
}

/// A resource past its warning line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hot {
    Memory,
    Cpu,
    Disk,
}

impl Hot {
    /// The warning on the page, so it never rests on colour alone.
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "Running hot",
            Self::Memory => "Pressure critical",
            Self::Disk => "Almost full",
        }
    }

    /// The closed pill's word beside [`Self::symbol`].
    pub fn word(self) -> &'static str {
        match self {
            Self::Cpu => "Hot",
            Self::Memory => "Memory",
            Self::Disk => "Disk",
        }
    }

    /// The SF Symbol for the resource.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memorychip",
            Self::Disk => "internaldrive",
        }
    }
}

/// Which resources are past their warning lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HotSet {
    pub cpu: bool,
    pub memory: bool,
    pub disk: bool,
}

impl HotSet {
    /// The most urgent warning: memory pressure, then CPU, then the disk.
    pub fn badge(self) -> Option<Hot> {
        [
            (self.memory, Hot::Memory),
            (self.cpu, Hot::Cpu),
            (self.disk, Hot::Disk),
        ]
        .into_iter()
        .find_map(|(hot, which)| hot.then_some(which))
    }
}

/// The warning lines, each with room between turning hot and cooling so a value near the line
/// does not flicker.
#[derive(Clone, Debug, Default)]
pub struct Warnings {
    hot: HotSet,
    cpu_high_since: Option<Instant>,
}

impl Warnings {
    /// CPU turns hot after [`CPU_HOLD`] at or above 90% and cools below 75%.
    pub fn update_cpu(&mut self, load: f64, at: Instant) {
        if load >= CPU_HOT {
            let since = *self.cpu_high_since.get_or_insert(at);
            if at.saturating_duration_since(since) >= CPU_HOLD {
                self.hot.cpu = true;
            }
            return;
        }
        self.cpu_high_since = None;
        if load < CPU_COOL {
            self.hot.cpu = false;
        }
    }

    /// Memory turns hot at critical pressure and cools at normal.
    pub fn update_memory(&mut self, pressure: MemoryPressure) {
        match pressure {
            MemoryPressure::Critical => self.hot.memory = true,
            MemoryPressure::Normal => self.hot.memory = false,
            MemoryPressure::Warning => {}
        }
    }

    /// A disk of 10 GB or more is almost full under 10% and 20 GB free, and cools at 12% or
    /// 24 GB free.
    pub fn update_disk(&mut self, disk: DiskReading) {
        if disk.total < DISK_SMALLEST {
            self.hot.disk = false;
        } else if disk.free_fraction() < DISK_HOT_FRACTION && disk.free < DISK_HOT_FREE {
            self.hot.disk = true;
        } else if disk.free_fraction() >= DISK_COOL_FRACTION || disk.free >= DISK_COOL_FREE {
            self.hot.disk = false;
        }
    }

    pub fn hot(&self) -> HotSet {
        self.hot
    }

    /// A CPU hold must be watched without a gap, so a stop starts it over.
    fn interrupt(&mut self) {
        self.cpu_high_since = None;
    }
}

/// One read of everything the page shows.
#[derive(Clone, Debug)]
pub struct Sample {
    pub at: Instant,
    /// `None` when the kernel would not say; the earlier baseline then stays.
    pub cpu: Option<CpuTicks>,
    pub memory: MemoryReading,
    pub disk: Option<DiskReading>,
    /// `None` when the kernel would not say; the earlier baseline then stays.
    pub network: Option<NetworkCounters>,
    pub processes: Vec<ProcessReading>,
    /// Every mounted volume; [`Monitor::record`] keeps the ejectable ones.
    pub volumes: Vec<Volume>,
}

/// What the page draws. Rates and process CPU are `None` and zero until a second read.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// The busy share of all cores, 0 to 1.
    pub cpu: Option<f64>,
    pub memory: MemoryReading,
    pub disk: Option<DiskReading>,
    pub network: Option<NetworkRate>,
    pub top: Vec<TopProcess>,
    pub volumes: Vec<Volume>,
    pub hot: HotSet,
}

impl Snapshot {
    /// One line that sums the Mac up, with any warning in words.
    pub fn home_line(&self) -> String {
        let warn = |hot: bool, which: Hot| {
            if hot {
                format!(", {}", which.label().to_lowercase())
            } else {
                String::new()
            }
        };
        let cpu = self.cpu.map_or_else(|| "—".to_owned(), percent);
        let mut parts = vec![
            format!("CPU {cpu}{}", warn(self.hot.cpu, Hot::Cpu)),
            format!(
                "Memory {:.1} of {:.1} GB{}",
                self.memory.used as f64 / GIB as f64,
                self.memory.total as f64 / GIB as f64,
                warn(self.hot.memory, Hot::Memory)
            ),
        ];
        if let Some(disk) = self.disk {
            parts.push(format!(
                "{} free{}",
                disk_size(disk.free),
                warn(self.hot.disk, Hot::Disk)
            ));
        }
        parts.join(" · ")
    }
}

/// The page's memory between reads: the last read, the warnings and the ejects.
#[derive(Clone, Debug, Default)]
pub struct Monitor {
    /// The last good read of each counter, kept apart so one failed read leaves the others.
    cpu: Option<CpuTicks>,
    network: Option<(Instant, NetworkCounters)>,
    processes: Option<(Instant, Vec<ProcessReading>)>,
    warnings: Warnings,
    ejections: Ejections,
}

impl Monitor {
    pub fn record(&mut self, sample: Sample) -> Snapshot {
        let at = sample.at;
        let cpu = sample.cpu.and_then(|current| {
            let load = self.cpu.and_then(|previous| cpu_load(previous, current));
            self.cpu = Some(current);
            load
        });
        if let Some(load) = cpu {
            self.warnings.update_cpu(load, at);
        }
        self.warnings.update_memory(sample.memory.pressure);
        if let Some(disk) = sample.disk {
            self.warnings.update_disk(disk);
        }
        let network = sample.network.and_then(|current| {
            let rate = self.network.and_then(|(then, previous)| {
                network_rate(previous, current, at.saturating_duration_since(then))
            });
            self.network = Some((at, current));
            rate
        });
        let (previous, elapsed) = self
            .processes
            .as_ref()
            .map_or((&[][..], Duration::ZERO), |(then, previous)| {
                (&previous[..], at.saturating_duration_since(*then))
            });
        let top = top_processes(previous, &sample.processes, elapsed);
        self.processes = Some((at, sample.processes));
        let volumes = ejectable(sample.volumes);
        self.ejections.retain_mounted(&volumes);
        Snapshot {
            cpu,
            memory: sample.memory,
            disk: sample.disk,
            network,
            top,
            volumes,
            hot: self.warnings.hot(),
        }
    }

    /// The page left the screen: the next read is a new baseline and pending ejects are no
    /// longer awaited. The warnings stay for the closed pill.
    pub fn stop(&mut self) {
        self.cpu = None;
        self.network = None;
        self.processes = None;
        self.warnings.interrupt();
        self.ejections.clear();
    }

    pub fn badge(&self) -> Option<Hot> {
        self.warnings.hot().badge()
    }

    pub fn ejections(&self) -> &Ejections {
        &self.ejections
    }

    pub fn ejections_mut(&mut self) -> &mut Ejections {
        &mut self.ejections
    }
}

/// The busy share of the ticks between two reads; `None` when no tick passed.
pub fn cpu_load(previous: CpuTicks, current: CpuTicks) -> Option<f64> {
    let delta = |now: u32, before: u32| u64::from(now.wrapping_sub(before));
    let busy = delta(current.user, previous.user)
        + delta(current.system, previous.system)
        + delta(current.nice, previous.nice);
    let total = busy + delta(current.idle, previous.idle);
    (total > 0).then(|| busy as f64 / total as f64)
}

/// Bytes per second between two reads. A counter that went back was reset with its interface,
/// so that direction reads 0 rather than a burst.
pub fn network_rate(
    previous: NetworkCounters,
    current: NetworkCounters,
    elapsed: Duration,
) -> Option<NetworkRate> {
    if elapsed.is_zero() {
        return None;
    }
    let per_second = |now: u64, before: u64| {
        let bytes = now.saturating_sub(before);
        (bytes as f64 / elapsed.as_secs_f64()).round() as u64
    };
    Some(NetworkRate {
        down: per_second(current.received, previous.received),
        up: per_second(current.sent, previous.sent),
    })
}

/// The [`TOP_PROCESSES`] busiest processes: by CPU since the last read, then footprint, name
/// and pid. A process with no earlier read, or whose CPU time went back because its pid was
/// reused, has no CPU yet.
pub fn top_processes(
    previous: &[ProcessReading],
    current: &[ProcessReading],
    elapsed: Duration,
) -> Vec<TopProcess> {
    let before: HashMap<i32, Duration> = previous
        .iter()
        .map(|process| (process.pid, process.cpu_time))
        .collect();
    let mut top: Vec<TopProcess> = current
        .iter()
        .map(|process| {
            let used = before
                .get(&process.pid)
                .and_then(|before| process.cpu_time.checked_sub(*before))
                .unwrap_or_default();
            let cpu = if elapsed.is_zero() {
                0.0
            } else {
                used.as_secs_f64() / elapsed.as_secs_f64()
            };
            TopProcess {
                pid: process.pid,
                name: process.name.clone(),
                cpu,
                footprint: process.footprint,
            }
        })
        .collect();
    top.sort_by(|left, right| {
        right
            .cpu
            .total_cmp(&left.cpu)
            .then_with(|| right.footprint.cmp(&left.footprint))
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.pid.cmp(&right.pid))
    });
    top.truncate(TOP_PROCESSES);
    top
}

/// Memory in binary units, as Activity Monitor counts it: "16.0 GB", "512 MB".
pub fn memory_size(bytes: u64) -> String {
    if bytes >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB as f64)
    } else {
        format!("{} MB", (bytes as f64 / MIB as f64).round())
    }
}

/// Disk space in decimal units, as Finder counts it, to three figures: "245 GB", "1.50 TB".
pub fn disk_size(bytes: u64) -> String {
    let (unit, name) = [(TB, "TB"), (GB, "GB"), (MB, "MB")]
        .into_iter()
        .find(|(unit, _)| bytes >= *unit)
        .unwrap_or((KB, "KB"));
    let value = bytes as f64 / unit as f64;
    let decimals = if value < 10.0 {
        2
    } else if value < 100.0 {
        1
    } else {
        0
    };
    format!("{value:.decimals$} {name}")
}

/// A network rate in decimal units: "1 KB/s", "1.2 MB/s".
pub fn rate(bytes_per_second: u64) -> String {
    if bytes_per_second >= GB {
        format!("{:.1} GB/s", bytes_per_second as f64 / GB as f64)
    } else if bytes_per_second >= MB {
        format!("{:.1} MB/s", bytes_per_second as f64 / MB as f64)
    } else {
        format!("{} KB/s", (bytes_per_second as f64 / KB as f64).round())
    }
}

/// A 0-to-1 share as a whole percentage.
pub fn percent(fraction: f64) -> String {
    format!("{}%", (fraction * 100.0).round())
}

#[cfg(test)]
mod tests;
