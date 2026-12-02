//! Headphone noise control: the modes, how macOS numbers them, and whether a switch can happen.

/// A listening mode, in the order the launcher lists its commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoiseControl {
    ActiveNoiseCancellation,
    Transparency,
    Adaptive,
    Off,
}

impl NoiseControl {
    pub const ALL: [Self; 4] = [
        Self::ActiveNoiseCancellation,
        Self::Transparency,
        Self::Adaptive,
        Self::Off,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::ActiveNoiseCancellation => "Active Noise Cancellation",
            Self::Transparency => "Transparency",
            Self::Adaptive => "Adaptive",
            Self::Off => "Off",
        }
    }

    /// The mode for the number macOS reports, where 0 means the headphones have no noise
    /// control.
    pub fn from_code(code: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.code() == code)
    }

    /// The number macOS takes for the mode.
    pub fn code(self) -> u32 {
        match self {
            Self::Off => 1,
            Self::ActiveNoiseCancellation => 2,
            Self::Transparency => 3,
            Self::Adaptive => 4,
        }
    }
}

/// What a switch request leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    Set(NoiseControl),
    /// The headphones are in that mode already.
    Already,
}

/// Why a switch cannot happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoHeadphones,
    Unsupported(NoiseControl),
}

impl Refusal {
    pub fn message(self) -> String {
        match self {
            Self::NoHeadphones => "No connected headphones have noise control.".to_owned(),
            Self::Unsupported(mode) => format!("These headphones do not offer {}.", mode.title()),
        }
    }
}

/// Decides a switch to `requested` for headphones now in `current`, or `None` when no
/// connected headphones have noise control, that offer the `supported` modes.
pub fn switch(
    current: Option<NoiseControl>,
    supported: &[NoiseControl],
    requested: NoiseControl,
) -> Result<Switch, Refusal> {
    let current = current.ok_or(Refusal::NoHeadphones)?;
    if current == requested {
        Ok(Switch::Already)
    } else if supported.contains(&requested) {
        Ok(Switch::Set(requested))
    } else {
        Err(Refusal::Unsupported(requested))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_read_back_and_zero_means_no_noise_control() {
        for mode in NoiseControl::ALL {
            assert_eq!(NoiseControl::from_code(mode.code()), Some(mode));
        }
        assert_eq!(NoiseControl::from_code(1), Some(NoiseControl::Off));
        assert_eq!(
            NoiseControl::from_code(2),
            Some(NoiseControl::ActiveNoiseCancellation)
        );
        assert_eq!(NoiseControl::from_code(0), None);
        assert_eq!(NoiseControl::from_code(9), None);
    }

    #[test]
    fn a_switch_needs_headphones_that_offer_the_mode_and_skips_the_current_one() {
        use NoiseControl::*;
        let pro = [Off, ActiveNoiseCancellation, Transparency];
        assert_eq!(
            switch(Some(Off), &pro, Transparency),
            Ok(Switch::Set(Transparency))
        );
        assert_eq!(
            switch(Some(Transparency), &pro, Transparency),
            Ok(Switch::Already)
        );
        assert_eq!(
            switch(Some(Off), &pro, Adaptive),
            Err(Refusal::Unsupported(Adaptive))
        );
        assert_eq!(switch(None, &pro, Off), Err(Refusal::NoHeadphones));
        assert_eq!(
            Refusal::Unsupported(Adaptive).message(),
            "These headphones do not offer Adaptive."
        );
        assert_eq!(
            Refusal::NoHeadphones.message(),
            "No connected headphones have noise control."
        );
    }
}
