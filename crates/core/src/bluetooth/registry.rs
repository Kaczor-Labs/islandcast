//! Battery levels that Bluetooth keyboards, mice and trackpads report through the I/O Registry,
//! read from the text `ioreg -r -l -c AppleDeviceManagementHIDEventService` prints.

/// Each device's address, in the form [`address`](super::address) gives, and battery percent.
pub fn hid_batteries(ioreg: &str) -> Vec<(String, u8)> {
    let mut found = Vec::new();
    let mut entry: (Option<String>, Option<u8>) = (None, None);
    for line in ioreg.lines().chain(["+-o"]) {
        let line = line.trim_start_matches([' ', '|']);
        if line.starts_with("+-o") {
            if let (Some(address), Some(level)) = std::mem::take(&mut entry) {
                found.push((address, level));
            }
        } else if let Some(value) = line.strip_prefix("\"BatteryPercent\" = ") {
            entry.1 = value.trim().parse().ok().filter(|level| *level <= 100);
        } else if let Some(value) = line.strip_prefix("\"DeviceAddress\" = ") {
            entry.0 = super::address(value.trim().trim_matches('"'));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_registry_entry_gives_its_address_and_level() {
        let ioreg = r#"+-o AppleDeviceManagementHIDEventService  <class AppleDeviceManagementHIDEventService, id 0x1000001>
    {
      "LowBatteryNotificationPercentage" = 2
      "BatteryPercent" = 81
      "DeviceAddress" = "F0-B3-EC-12-34-56"
      "Product" = "Mouse"
    }
    
+-o AppleDeviceManagementHIDEventService  <class AppleDeviceManagementHIDEventService, id 0x1000002>
    {
      "DeviceAddress" = "f0-b3-ec-12-34-57"
      "BatteryPercent" = 7
    }
+-o AppleDeviceManagementHIDEventService  <class AppleDeviceManagementHIDEventService, id 0x1000003>
  | {
  |   "BatteryPercent" = 50
  | }
"#;
        assert_eq!(
            hid_batteries(ioreg),
            [
                ("f0:b3:ec:12:34:56".to_owned(), 81),
                ("f0:b3:ec:12:34:57".to_owned(), 7)
            ]
        );
        assert!(hid_batteries("").is_empty());
    }
}
