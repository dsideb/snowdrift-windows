//! Why the snow is paused, for the tray icon's tooltip.

/// Why no monitor shows snow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PauseReason {
    /// "Pause snow" in the tray menu.
    User = 1,
    Battery,
    AnimationsOff,
    /// A game in exclusive full screen, or presentation mode.
    Game,
    /// A maximised or fullscreen window on every monitor with snow.
    Windows,
}

/// What `PauseReason::of` decides from.
#[derive(Clone, Copy, Debug, Default)]
pub struct PauseState {
    pub user: bool,
    /// On battery, and set to pause then.
    pub battery: bool,
    /// Windows animations are off, and set to pause then.
    pub animations_off: bool,
    pub game: bool,
}

impl PauseReason {
    /// The reason that pauses every monitor at once, if any. The one that
    /// lasts longest unless the user acts comes first.
    pub fn of(s: PauseState) -> Option<Self> {
        if s.user {
            Some(Self::User)
        } else if s.battery {
            Some(Self::Battery)
        } else if s.animations_off {
            Some(Self::AnimationsOff)
        } else if s.game {
            Some(Self::Game)
        } else {
            None
        }
    }

    /// The reason stored as `reason as u8`; 0 is not paused.
    pub fn from_u8(n: u8) -> Option<Self> {
        [
            Self::User,
            Self::Battery,
            Self::AnimationsOff,
            Self::Game,
            Self::Windows,
        ]
        .into_iter()
        .find(|r| *r as u8 == n)
    }

    /// For the tooltip, after "Snowdrift".
    pub fn text(self) -> &'static str {
        match self {
            Self::User => "paused",
            Self::Battery => "paused on battery",
            Self::AnimationsOff => "paused, Windows animations are off",
            Self::Game => "paused during a game or presentation",
            Self::Windows => "paused behind a maximised window",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_own_pause_comes_first() {
        let all = PauseState {
            user: true,
            battery: true,
            animations_off: true,
            game: true,
        };
        assert_eq!(PauseReason::of(all), Some(PauseReason::User));
        let resumed = PauseState { user: false, ..all };
        assert_eq!(PauseReason::of(resumed), Some(PauseReason::Battery));
        assert_eq!(PauseReason::of(PauseState::default()), None);
    }

    #[test]
    fn numbers_round_trip() {
        assert_eq!(PauseReason::from_u8(0), None);
        for n in 1..=5 {
            assert_eq!(PauseReason::from_u8(n).map(|r| r as u8), Some(n));
        }
        assert_eq!(PauseReason::from_u8(6), None);
    }
}
