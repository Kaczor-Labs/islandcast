use std::time::{Duration, Instant};

use core_rules::system_monitor::{
    self, CpuTicks, DiskReading, EjectOutcome, MemoryPressure, MemoryReading, Monitor,
    NetworkCounters, ProcessReading, Sample, Volume, VolumeFlags,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(in crate::native) enum Input {
    Stop,
    Sample {
        cpu: Option<[u32; 4]>,
        used: u64,
        total: u64,
        pressure: u8,
        disk: Option<[u64; 2]>,
        network: Option<[u64; 2]>,
        processes: Vec<Process>,
        volumes: Vec<Mounted>,
    },
    BeginEject {
        path: String,
    },
    FinishEject {
        path: String,
        ejected: bool,
        holder: Option<String>,
    },
}

#[derive(Deserialize)]
pub(in crate::native) struct Process {
    pid: i32,
    name: String,
    cpu_ns: u64,
    footprint: u64,
}

#[derive(Deserialize)]
pub(in crate::native) struct Mounted {
    path: String,
    name: String,
    ejectable: Option<bool>,
    internal: Option<bool>,
    local: Option<bool>,
}

#[derive(Default)]
pub(in crate::native) struct Page {
    monitor: Monitor,
    volumes: Vec<Volume>,
}

impl Page {
    pub(in crate::native) fn update(&mut self, input: Input) -> Value {
        let snapshot = match input {
            Input::Stop => {
                self.monitor.stop();
                self.volumes.clear();
                return Value::Null;
            }
            Input::Sample {
                cpu,
                used,
                total,
                pressure,
                disk,
                network,
                processes,
                volumes,
            } => {
                let pressure = match pressure {
                    4 => MemoryPressure::Critical,
                    2 => MemoryPressure::Warning,
                    _ => MemoryPressure::Normal,
                };
                self.monitor.record(Sample {
                    at: Instant::now(),
                    cpu: cpu.map(|[user, system, idle, nice]| CpuTicks {
                        user,
                        system,
                        idle,
                        nice,
                    }),
                    memory: MemoryReading {
                        used,
                        total,
                        pressure,
                    },
                    disk: disk.map(|[total, free]| DiskReading { total, free }),
                    network: network.map(|[received, sent]| NetworkCounters { received, sent }),
                    processes: processes
                        .into_iter()
                        .map(|process| ProcessReading {
                            pid: process.pid,
                            name: process.name,
                            cpu_time: Duration::from_nanos(process.cpu_ns),
                            footprint: process.footprint,
                        })
                        .collect(),
                    volumes: volumes
                        .into_iter()
                        .map(|volume| Volume {
                            flags: VolumeFlags {
                                root: Some(volume.path == "/"),
                                local: volume.local,
                                internal: volume.internal,
                                ejectable: volume.ejectable,
                            },
                            path: volume.path,
                            name: volume.name,
                        })
                        .collect(),
                })
            }
            Input::BeginEject { path } => {
                return json!(
                    self.volumes.iter().any(|volume| volume.path == path)
                        && self.monitor.ejections_mut().begin(&path)
                );
            }
            Input::FinishEject {
                path,
                ejected,
                holder,
            } => {
                let outcome = if ejected {
                    EjectOutcome::Ejected
                } else {
                    EjectOutcome::Busy(holder)
                };
                self.monitor.ejections_mut().finish(&path, outcome);
                return json!(self.monitor.ejections().state(&path).label());
            }
        };
        self.volumes.clone_from(&snapshot.volumes);
        let volumes: Vec<_> = snapshot
            .volumes
            .iter()
            .map(|volume| {
                json!({
                    "id": volume.path, "title": volume.name,
                    "detail": self.monitor.ejections().state(&volume.path).label(),
                })
            })
            .collect();
        let processes: Vec<_> = snapshot.top.iter().map(|process| json!({
            "id": process.pid.to_string(), "title": process.name, "detail": format!("{} CPU · {}",
                system_monitor::percent(process.cpu), system_monitor::memory_size(process.footprint))
        })).collect();
        let badge = snapshot.hot.badge();
        json!({
            "line": snapshot.home_line(), "badge": badge.map(|badge| badge.word()), "symbol": badge.map(|badge| badge.symbol()),
            "disk": snapshot.disk.map(|disk| format!("{} used of {}",
                system_monitor::disk_size(disk.used()), system_monitor::disk_size(disk.total))),
            "network": snapshot.network.map(|rate| format!("↓ {} · ↑ {}", system_monitor::rate(rate.down), system_monitor::rate(rate.up))),
            "volumes": volumes, "processes": processes,
        })
    }
}
