//! Which product a daemon serves. Chosen once, when it starts.

/// The setting a daemon reads its product from.
pub const DAEMON_PRODUCT_VARIABLE: &str = "TERMLOOP_PRODUCT";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DaemonProduct {
    /// One person's app. Nothing of TermLoop Teams runs.
    Desktop,
    #[default]
    Teams,
}

impl DaemonProduct {
    /// Older installers explicitly set TERMLOOP_PRODUCT=teams.
    pub fn from_setting(value: Option<&str>) -> Result<Self, String> {
        match value {
            None | Some("teams") => Ok(Self::Teams),
            Some(value) => Err(format!(
                "{DAEMON_PRODUCT_VARIABLE} must be teams, not '{}'",
                value.escape_debug()
            )),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Teams => "teams",
        }
    }

    pub const fn is_teams(self) -> bool {
        matches!(self, Self::Teams)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_teams_and_defaults_to_it() {
        assert_eq!(DaemonProduct::default(), DaemonProduct::Teams);
        for value in [None, Some("teams")] {
            assert_eq!(DaemonProduct::from_setting(value), Ok(DaemonProduct::Teams));
        }
        for wrong in ["desktop", "", "Teams", "team", " teams", "1"] {
            let message = DaemonProduct::from_setting(Some(wrong)).unwrap_err();
            assert!(message.contains(DAEMON_PRODUCT_VARIABLE), "{message}");
            assert!(message.contains(&format!("'{wrong}'")), "{message}");
        }
    }
}
