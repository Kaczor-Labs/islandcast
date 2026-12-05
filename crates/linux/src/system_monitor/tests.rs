use super::*;
use std::fs;
use std::time::Duration;

const STAT: &str = "cpu  4705 356 584 3699 23 23 0 2 0 0\ncpu0 1 2 3 4 5 6 7 8 9 10\nintr 1 2\n";
const MEMINFO: &str = "MemTotal:       16314660 kB\nMemFree:         1022768 kB\nMemAvailable:    9000000 kB\nBuffers:          102400 kB\n";
const NET_DEV: &str = "Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 1000      10    0    0    0     0          0         0     1000      10    0    0    0     0       0          0
  eth0: 123456    100    0    0    0     0          0         0    654321     90    0    0    0     0       0          0
wlan0:9000 1 0 0 0 0 0 0 1000 1 0 0 0 0 0 0
";
const PID_STAT: &str = "1234 (Web (Content)) S 1 1234 1234 0 -1 4194560 100 0 0 0 250 50 0 0 20 0 30 0 5000 1000000 2560 18446744073709551615 1 1 0 0 0\n";
const MOUNTS: &str = "/dev/nvme0n1p2 / ext4 rw,relatime 0 0
proc /proc proc rw,nosuid 0 0
/dev/sda1 /run/media/user/My\\040Disk vfat rw 0 0
tmpfs /tmp tmpfs rw 0 0
";

#[test]
fn cpu_ticks_fold_irq_and_steal_into_system_and_iowait_into_idle() {
    assert_eq!(
        parse_cpu(STAT),
        Some(CpuTicks {
            user: 4705,
            nice: 356,
            system: 584 + 23 + 2,
            idle: 3699 + 23,
        })
    );
    let max = u64::MAX;
    assert_eq!(
        parse_cpu(&format!(
            "cpu  {max} {max} {max} {max} {max} {max} {max} {max}\n"
        )),
        Some(CpuTicks {
            user: u32::MAX,
            nice: u32::MAX,
            system: u32::MAX - 3,
            idle: u32::MAX - 1,
        })
    );
    assert_eq!(parse_cpu("intr 1 2\n"), None);
    assert_eq!(parse_cpu("cpu  1 2\n"), None);
}

#[test]
fn memory_used_is_total_minus_available() {
    assert_eq!(
        parse_meminfo(MEMINFO),
        Some(MemoryReading {
            used: (16_314_660 - 9_000_000) * 1024,
            total: 16_314_660 * 1024,
            pressure: MemoryPressure::Normal,
        })
    );
    assert_eq!(parse_meminfo("MemTotal: 10 kB\n"), None);
}

#[test]
fn network_counters_sum_every_interface_but_loopback() {
    assert_eq!(
        parse_net_dev(NET_DEV),
        NetworkCounters {
            received: 123_456 + 9000,
            sent: 654_321 + 1000,
        }
    );
}

#[test]
fn a_process_keeps_a_name_with_parentheses_and_counts_ticks_and_pages() {
    assert_eq!(
        parse_pid_stat(PID_STAT, 100, 4096),
        Some(ProcessReading {
            pid: 1234,
            name: "Web (Content)".into(),
            cpu_time: Duration::from_secs(3),
            footprint: 2560 * 4096,
        })
    );
    assert_eq!(parse_pid_stat("1234 (x S 1", 100, 4096), None);
    assert_eq!(parse_pid_stat("", 100, 4096), None);
    assert_eq!(parse_pid_stat(PID_STAT, 0, 4096), None);
    let huge = format!(
        "9 (x) S 1 1 1 0 -1 0 0 0 0 0 {} 0 0 0 20 0 1 0 1 1 {} 0\n",
        u64::MAX,
        u64::MAX
    );
    let reading = parse_pid_stat(&huge, 1, 4096).unwrap();
    assert_eq!(reading.cpu_time, Duration::from_secs(u64::MAX));
    assert_eq!(reading.footprint, u64::MAX);
    assert_eq!(
        parse_pid_stat(&huge, 3, 4096).unwrap().cpu_time,
        Duration::new(u64::MAX / 3, 0)
    );
}

#[test]
fn mounts_keep_block_devices_and_unescape_paths() {
    assert_eq!(
        parse_mounts(MOUNTS),
        vec![
            Mount {
                device: "/dev/nvme0n1p2".into(),
                path: "/".into(),
                fstype: "ext4".into(),
            },
            Mount {
                device: "/dev/sda1".into(),
                path: "/run/media/user/My Disk".into(),
                fstype: "vfat".into(),
            },
        ]
    );
}

#[test]
fn a_proc_folder_is_read_only_when_asked() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("stat"), STAT).unwrap();
    fs::write(root.path().join("meminfo"), MEMINFO).unwrap();
    fs::create_dir_all(root.path().join("net")).unwrap();
    fs::write(root.path().join("net/dev"), NET_DEV).unwrap();
    fs::create_dir_all(root.path().join("self")).unwrap();
    fs::write(root.path().join("mounts"), MOUNTS).unwrap();
    for (pid, line) in [
        ("1234", PID_STAT),
        (
            "77",
            "77 (sh) R 1 1 1 0 -1 0 0 0 0 0 10 10 0 0 20 0 1 0 1 1 10 0\n",
        ),
    ] {
        fs::create_dir_all(root.path().join(pid)).unwrap();
        fs::write(root.path().join(pid).join("stat"), line).unwrap();
    }
    fs::create_dir_all(root.path().join("999")).unwrap();
    let proc = Proc::at(root.path(), 100, 4096);
    assert_eq!(proc.cpu().unwrap().user, 4705);
    assert_eq!(proc.memory().unwrap().total, 16_314_660 * 1024);
    assert_eq!(proc.network().unwrap().received, 132_456);
    assert_eq!(proc.mounts().unwrap().len(), 2);
    let mut pids: Vec<i32> = proc.processes().unwrap().iter().map(|p| p.pid).collect();
    pids.sort_unstable();
    assert_eq!(pids, vec![77, 1234]);
}

#[test]
fn disk_space_comes_from_statvfs() {
    let dir = tempfile::tempdir().unwrap();
    let reading = disk(dir.path()).unwrap();
    assert!(reading.total > 0 && reading.free <= reading.total);
    assert!(disk(&dir.path().join("missing")).is_err());
}
