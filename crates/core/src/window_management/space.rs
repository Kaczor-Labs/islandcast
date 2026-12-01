// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Model/SpaceGesture.swift @ 57e29b4909535f49af12ecfab5d324f618936ac3

use super::BuiltIn;

/// Direction along the ordered Spaces on the active display.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpaceDirection {
    Previous,
    Next,
}

impl SpaceDirection {
    pub fn for_command(command: BuiltIn) -> Option<Self> {
        match command {
            BuiltIn::PreviousSpace => Some(Self::Previous),
            BuiltIn::NextSpace => Some(Self::Next),
            _ => None,
        }
    }

    pub fn reversed(self) -> Self {
        match self {
            Self::Previous => Self::Next,
            Self::Next => Self::Previous,
        }
    }

    fn sign(self) -> f64 {
        match self {
            Self::Previous => -1.0,
            Self::Next => 1.0,
        }
    }
}

/// A Dock swipe sends every phase, in order, even on the legacy path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpacePhase {
    Began = 1,
    Changed = 2,
    Ended = 4,
}

impl SpacePhase {
    pub const ALL: [Self; 3] = [Self::Began, Self::Changed, Self::Ended];
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpaceField {
    Integer(u32, i64),
    Double(u32, f64),
}

const VELOCITY: f64 = 1000.0;
const POSITION: f64 = 0.1;
const FLUID_PROGRESS: f64 = 0.000016;

/// Returns the legacy or macOS 27 event fields as numbers, independent of CoreGraphics.
pub fn space_fields(
    phase: SpacePhase,
    direction: SpaceDirection,
    augmented: bool,
    timestamp: u64,
) -> Vec<SpaceField> {
    use SpaceField::{Double, Integer};

    let sign = direction.sign();
    let progress = if augmented {
        FLUID_PROGRESS
    } else {
        f64::from(f32::from_bits(1))
    };
    let mut fields = vec![
        Integer(55, 30),
        Integer(110, 23),
        Integer(132, phase as i64),
        Double(124, sign * progress),
        Integer(123, 1),
    ];
    if augmented {
        fields.extend([
            Integer(134, phase as i64),
            Double(138, 3.0),
            Double(169, timestamp as f64),
            Double(125, POSITION),
        ]);
        if phase == SpacePhase::Ended {
            fields.push(Double(129, sign * VELOCITY));
        }
    } else {
        fields.extend([Double(129, sign * VELOCITY), Double(130, sign * VELOCITY)]);
    }
    fields
}

/// Appends the macOS 27 IOHID queue record to the supported serialized CGEvent version.
pub fn augment_space_event(
    bytes: &[u8],
    phase: SpacePhase,
    direction: SpaceDirection,
    timestamp: u64,
) -> Option<Vec<u8>> {
    if !bytes.starts_with(&[0, 0, 0, 2]) {
        return None;
    }
    let has_velocity = phase == SpacePhase::Ended;
    let count = if has_velocity { 2u32 } else { 1 };
    let mut result = bytes.to_vec();
    let payload_length = if has_velocity { 96u16 } else { 68 };
    result.extend(payload_length.to_be_bytes());
    result.extend(4205u16.to_be_bytes());
    result.extend(timestamp.to_le_bytes());
    result.extend([0; 16]);
    result.extend(count.to_le_bytes());
    event_header(&mut result, 40, 23, (phase as u32) << 24, 0);
    result.extend(fixed_16_16(POSITION).to_le_bytes());
    result.extend([0; 12]);
    result.extend(1u16.to_le_bytes());
    result.extend(3u16.to_le_bytes());
    result.extend(fixed_16_16(direction.sign() * FLUID_PROGRESS).to_le_bytes());
    if has_velocity {
        event_header(&mut result, 28, 9, 0, 1);
        result.extend(fixed_16_16(direction.sign() * VELOCITY).to_le_bytes());
        result.extend([0; 8]);
    }
    Some(result)
}

fn event_header(bytes: &mut Vec<u8>, size: u32, kind: u32, options: u32, depth: u8) {
    bytes.extend(size.to_le_bytes());
    bytes.extend(kind.to_le_bytes());
    bytes.extend(options.to_le_bytes());
    bytes.extend([depth, 0, 0, 0]);
}

fn fixed_16_16(value: f64) -> i32 {
    let fixed = (value * 65_536.0) as i32;
    if fixed == 0 {
        value.signum() as i32
    } else {
        fixed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_posts_all_phases_and_velocity_with_the_direction_sign() {
        for phase in SpacePhase::ALL {
            let fields = space_fields(phase, SpaceDirection::Previous, false, 1);
            assert!(fields.contains(&SpaceField::Integer(132, phase as i64)));
            assert!(fields.contains(&SpaceField::Double(129, -1000.0)));
            assert!(fields.contains(&SpaceField::Double(130, -1000.0)));
        }
    }

    #[test]
    fn augmented_records_encode_signed_progress_and_velocity_only_at_end() {
        let version = [0, 0, 0, 2];
        assert!(
            augment_space_event(&[0, 0, 0, 1], SpacePhase::Began, SpaceDirection::Next, 42)
                .is_none()
        );
        let began =
            augment_space_event(&version, SpacePhase::Began, SpaceDirection::Previous, 42).unwrap();
        assert_eq!(&began[4..8], &[0, 68, 0x10, 0x6d]);
        assert_eq!(&began[8..16], &42u64.to_le_bytes());
        assert_eq!(began.len(), 76);
        assert_eq!(&began[72..76], &(-1i32).to_le_bytes());
        let ended =
            augment_space_event(&version, SpacePhase::Ended, SpaceDirection::Next, 42).unwrap();
        assert_eq!(ended.len(), 104);
        assert_eq!(&ended[36..40], &40u32.to_le_bytes());
        assert_eq!(&ended[76..80], &28u32.to_le_bytes());
        assert_eq!(&ended[92..96], &65_536_000i32.to_le_bytes());
    }
}
