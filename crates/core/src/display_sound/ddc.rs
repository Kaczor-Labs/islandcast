// Ported from Vorssaint Utils, Sources/Vorssaint/Services/Display/BrightnessSupport.swift,
// bf4836d, GPL-3.0-or-later.

/// MCCS controls used by display brightness and monitor speakers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Vcp {
    Luminance = 0x10,
    Volume = 0x62,
    Mute = 0x8d,
}

pub const DDC_HOST: u32 = 0x51;
pub const ASSUMED_MAXIMUM: u16 = 100;
pub const DDC_REPLY_LENGTH: usize = 11;

/// Returns the DDC address for the HDMI converter or a standard display.
pub fn ddc_chip(provider: Option<&str>) -> u32 {
    if provider == Some("AppleDCPMCDP29XX") {
        0xb7
    } else {
        0x37
    }
}

fn seal<const N: usize>(mut packet: [u8; N]) -> [u8; N] {
    packet[N - 1] = packet[..N - 1]
        .iter()
        .fold(0x6e ^ 0x51, |sum, byte| sum ^ byte);
    packet
}

/// Encodes a VCP read request.
pub fn ddc_request(code: Vcp) -> [u8; 4] {
    seal([0x82, 0x01, code as u8, 0])
}

/// Encodes a VCP write.
pub fn ddc_write(code: Vcp, value: u16) -> [u8; 6] {
    let [high, low] = value.to_be_bytes();
    seal([0x84, 0x03, code as u8, high, low, 0])
}

/// Validates a VCP reply and returns the current value and maximum.
pub fn ddc_reply(reply: &[u8], code: Vcp) -> Option<(u16, u16)> {
    let &[
        0x6e,
        0x88,
        0x02,
        0,
        control,
        _,
        max_high,
        max_low,
        high,
        low,
        _,
    ] = reply
    else {
        return None;
    };
    if control != code as u8 || reply.iter().fold(0x50, |sum, byte| sum ^ byte) != 0 {
        return None;
    }
    let maximum = u16::from_be_bytes([max_high, max_low]);
    let current = u16::from_be_bytes([high, low]);
    (maximum > 0 && current <= maximum).then_some((current, maximum))
}

/// Converts a normalized level to a monitor's reported scale.
pub fn ddc_value(share: f64, maximum: u16) -> u16 {
    if !share.is_finite() {
        return 0;
    }
    (share.clamp(0.0, 1.0) * f64::from(maximum)).round() as u16
}

/// Converts a monitor's VCP value to a normalized level.
pub fn ddc_share(value: u16, maximum: u16) -> f64 {
    if maximum == 0 {
        0.0
    } else {
        (f64::from(value) / f64::from(maximum)).min(1.0)
    }
}

/// Serialized access to the DDC links discovered for a display UUID.
pub trait Ddc {
    /// Rebuilds the UUID-to-link cache from the current service registry.
    fn discover(&mut self);

    /// Reports whether a link was discovered for this display.
    fn has_link(&self, uuid: &str) -> bool;

    /// Sends a request or write on the named link.
    fn send(&mut self, uuid: &str, packet: &[u8]) -> bool;

    /// Receives a reply from the named link.
    fn receive(&mut self, uuid: &str) -> Option<[u8; DDC_REPLY_LENGTH]>;
}

pub(super) fn read(
    bus: &mut impl Ddc,
    uuid: &str,
    code: Vcp,
    attempts: usize,
) -> (bool, Option<(u16, u16)>) {
    read_while(bus, uuid, code, attempts, &|| false)
}

pub(super) fn read_while(
    bus: &mut impl Ddc,
    uuid: &str,
    code: Vcp,
    attempts: usize,
    cancelled: &impl Fn() -> bool,
) -> (bool, Option<(u16, u16)>) {
    let mut sent = false;
    for _ in 0..attempts {
        if cancelled() {
            break;
        }
        if bus.send(uuid, &ddc_request(code)) {
            sent = true;
            if let Some(reply) = bus.receive(uuid).and_then(|bytes| ddc_reply(&bytes, code)) {
                return (true, Some(reply));
            }
        }
    }
    (sent, None)
}
