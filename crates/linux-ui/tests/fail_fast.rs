#![cfg(all(target_os = "linux", feature = "gtk"))]

use std::process::Command;

#[test]
fn missing_wayland_display_exits_with_code_1() {
    let bin = env!("CARGO_BIN_EXE_islandcast-ui");
    let out = Command::new(bin)
        .env("WAYLAND_DISPLAY", "")
        .env_remove("DISPLAY")
        .output()
        .expect("run islandcast-ui");
    assert_eq!(
        out.status.code(),
        Some(1),
        "expected exit 1 without WAYLAND_DISPLAY, got {:?}, stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !out.stderr.is_empty(),
        "expected one diagnostic line on stderr"
    );
}

#[test]
fn version_flag_exits_0_without_display() {
    let bin = env!("CARGO_BIN_EXE_islandcast-ui");
    let out = Command::new(bin)
        .arg("--version")
        .env("WAYLAND_DISPLAY", "")
        .env_remove("DISPLAY")
        .output()
        .expect("run islandcast-ui --version");
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("islandcast-ui"), "stdout={stdout}");
}

#[test]
fn help_flag_exits_0_and_bad_renderer_exits_2() {
    let bin = env!("CARGO_BIN_EXE_islandcast-ui");
    let help = Command::new(bin)
        .arg("--help")
        .env("WAYLAND_DISPLAY", "")
        .output()
        .expect("run islandcast-ui --help");
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).contains("--renderer"));

    let bad = Command::new(bin)
        .args(["--renderer", "vulkan"])
        .env("WAYLAND_DISPLAY", "")
        .output()
        .expect("run islandcast-ui --renderer vulkan");
    assert_eq!(bad.status.code(), Some(2));
}
