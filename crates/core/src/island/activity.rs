/// The role of the content shown on the resting island.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Role {
    Level,
    Alarm,
    Archive,
    SystemNotice,
    Bluetooth,
    Script,
    Dictation,
    Countdown,
    Push,
    Download,
    Music,
    SystemMonitor,
}

impl Role {
    /// Returns the highest-priority role present in the mask.
    pub fn first_present(active: u16) -> Option<Self> {
        const ORDER: [Role; 12] = [
            Role::Level,
            Role::Alarm,
            Role::Archive,
            Role::SystemNotice,
            Role::Bluetooth,
            Role::Script,
            Role::Dictation,
            Role::Countdown,
            Role::Push,
            Role::Download,
            Role::Music,
            Role::SystemMonitor,
        ];
        ORDER.get(active.trailing_zeros() as usize).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::Role;

    #[test]
    fn resting_pill_uses_the_first_of_twelve_roles() {
        let expected = [
            Role::Level,
            Role::Alarm,
            Role::Archive,
            Role::SystemNotice,
            Role::Bluetooth,
            Role::Script,
            Role::Dictation,
            Role::Countdown,
            Role::Push,
            Role::Download,
            Role::Music,
            Role::SystemMonitor,
        ];
        for (index, role) in expected.into_iter().enumerate() {
            assert_eq!(Role::first_present(u16::MAX << index), Some(role));
        }
        assert_eq!(Role::first_present(0), None);
        assert_eq!(Role::first_present(1 << 12), None);
    }
}
