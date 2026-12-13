//! The update check's pure parts: reading GitHub's "latest release" answer,
//! comparing versions, and the small state file that remembers the last
//! check across restarts.

/// A release version: `major.minor.patch`, with or without a leading `v`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        // Ignore a pre-release or build suffix: "1.2.3-beta" is 1.2.3.
        let s = s.split(['-', '+']).next()?;
        let mut parts = s.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().map_or(Some(0), |p| p.parse().ok())?;
        let patch = parts.next().map_or(Some(0), |p| p.parse().ok())?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self(major, minor, patch))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The `tag_name` of GitHub's `releases/latest` answer.
pub fn tag_name(json: &str) -> Option<String> {
    let key = "\"tag_name\"";
    let rest = &json[json.find(key)? + key.len()..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    let tag = &rest[..end];
    // A tag is a short plain name; anything else is not one we made.
    (!tag.is_empty() && tag.len() <= 40 && !tag.contains('\\')).then(|| tag.to_string())
}

/// What the update check remembers between runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// When GitHub was last asked, in seconds since 1970 (0: never).
    pub checked: u64,
    /// The latest release's tag then, if there was one.
    pub latest: Option<String>,
    /// The newest version the user was told about with a notification.
    pub notified: Option<String>,
}

impl State {
    pub fn from_text(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "checked" => s.checked = v.parse().unwrap_or(0),
                "latest" if !v.is_empty() => s.latest = Some(v.to_string()),
                "notified" if !v.is_empty() => s.notified = Some(v.to_string()),
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        format!(
            "checked = {}\nlatest = {}\nnotified = {}\n",
            self.checked,
            self.latest.as_deref().unwrap_or(""),
            self.notified.as_deref().unwrap_or(""),
        )
    }

    /// The latest release, if it is newer than `current`.
    pub fn newer_than(&self, current: Version) -> Option<Version> {
        let v = Version::parse(self.latest.as_deref()?)?;
        (v > current).then_some(v)
    }

    /// Whether the user still has to be told about `v`.
    pub fn should_notify(&self, v: Version) -> bool {
        self.notified
            .as_deref()
            .and_then(Version::parse)
            .is_none_or(|n| n < v)
    }
}

/// How often GitHub is asked.
pub const CHECK_EVERY_SECS: u64 = 24 * 60 * 60;

/// Whether a check is due at `now` (seconds since 1970).
pub fn due(state: &State, now: u64) -> bool {
    // A clock set back also counts as due.
    state.checked == 0 || now < state.checked || now - state.checked >= CHECK_EVERY_SECS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(Version::parse("v0.16.0"), Some(Version(0, 16, 0)));
        assert_eq!(Version::parse("1.2"), Some(Version(1, 2, 0)));
        assert_eq!(Version::parse("2"), Some(Version(2, 0, 0)));
        assert_eq!(Version::parse("1.2.3-beta.1"), Some(Version(1, 2, 3)));
        assert_eq!(Version::parse("1.2.3.4"), None);
        assert_eq!(Version::parse("latest"), None);
        assert!(Version(0, 16, 0) > Version(0, 15, 9));
        assert!(Version(1, 0, 0) > Version(0, 99, 99));
        assert_eq!(Version(0, 16, 1).to_string(), "0.16.1");
    }

    #[test]
    fn reads_the_tag() {
        let json = r#"{"url":"https://api.github.com/x","html_url":"https://github.com/x",
            "id":1,"tag_name" : "v0.16.0","name":"Snowdrift 0.16.0","draft":false}"#;
        assert_eq!(tag_name(json).as_deref(), Some("v0.16.0"));
        assert_eq!(tag_name(r#"{"message":"Not Found"}"#), None);
        assert_eq!(tag_name(r#"{"tag_name":""}"#), None);
        assert_eq!(tag_name(r#"{"tag_name":null}"#), None);
    }

    #[test]
    fn state_round_trip() {
        let s = State {
            checked: 1_765_000_000,
            latest: Some("v0.16.0".into()),
            notified: None,
        };
        assert_eq!(State::from_text(&s.to_text()), s);
        assert_eq!(
            State::from_text("garbage\n= x\nchecked = no"),
            State::default()
        );
    }

    #[test]
    fn newer_and_notify() {
        let mut s = State {
            latest: Some("v0.16.0".into()),
            ..State::default()
        };
        assert_eq!(s.newer_than(Version(0, 15, 0)), Some(Version(0, 16, 0)));
        assert_eq!(s.newer_than(Version(0, 16, 0)), None);
        assert!(s.should_notify(Version(0, 16, 0)));
        s.notified = Some("0.16.0".into());
        assert!(!s.should_notify(Version(0, 16, 0)));
        assert!(s.should_notify(Version(0, 16, 1)));
    }

    #[test]
    fn due_daily() {
        let s = State {
            checked: 1000,
            ..State::default()
        };
        assert!(!due(&s, 1000 + CHECK_EVERY_SECS - 1));
        assert!(due(&s, 1000 + CHECK_EVERY_SECS));
        assert!(due(&s, 999));
        assert!(due(&State::default(), 5));
    }
}
