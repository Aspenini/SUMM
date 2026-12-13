//! Version types: Smash Ultimate game versions and loosely formatted framework release tags.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::SummError;

/// A Smash Ultimate update version such as `13.0.3`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GameVersion {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

impl GameVersion {
    pub const fn new(major: u16, minor: u16, patch: u16) -> Self {
        Self { major, minor, patch }
    }
}

impl fmt::Display for GameVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl FromStr for GameVersion {
    type Err = SummError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim().trim_start_matches(['v', 'V']);
        let mut it = s.split('.');
        let mut next = |name: &str| -> Result<u16, SummError> {
            match it.next() {
                None => Ok(0),
                Some(p) => p.trim().parse::<u16>().map_err(|_| {
                    SummError::InvalidInput(format!("invalid {name} component in game version {s:?}"))
                }),
            }
        };
        let major = next("major")?;
        let minor = next("minor")?;
        let patch = next("patch")?;
        if it.next().is_some() {
            return Err(SummError::InvalidInput(format!("too many components in game version {s:?}")));
        }
        Ok(GameVersion { major, minor, patch })
    }
}

impl Serialize for GameVersion {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for GameVersion {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// A framework release identifier. Upstream tags are not uniformly semver
/// (`v4.1.4`, `1.1.3`, `beta`), so non-numeric tags are kept verbatim and never
/// assumed to be newer or older than numbered releases.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FrameworkVersion {
    Semver(semver::Version),
    Named(String),
}

impl FrameworkVersion {
    pub fn parse(tag: &str) -> Self {
        let t = tag.trim();
        let stripped = t.strip_prefix(['v', 'V']).unwrap_or(t);
        if let Ok(v) = semver::Version::parse(stripped) {
            return FrameworkVersion::Semver(v);
        }
        // Pad `1.2` -> `1.2.0`, `4` -> `4.0.0`.
        let numeric: Vec<&str> = stripped.split('.').collect();
        if !numeric.is_empty()
            && numeric.len() <= 3
            && numeric.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        {
            let mut parts = numeric.iter().map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
            while parts.len() < 3 {
                parts.push(0);
            }
            return FrameworkVersion::Semver(semver::Version::new(parts[0], parts[1], parts[2]));
        }
        FrameworkVersion::Named(t.to_string())
    }

    /// Ordering between two versions, `None` when they are not comparable.
    pub fn compare(&self, other: &FrameworkVersion) -> Option<Ordering> {
        match (self, other) {
            (FrameworkVersion::Semver(a), FrameworkVersion::Semver(b)) => Some(a.cmp(b)),
            (FrameworkVersion::Named(a), FrameworkVersion::Named(b)) if a == b => Some(Ordering::Equal),
            _ => None,
        }
    }

    /// Matches a manifest-style requirement: an exact tag, `*`, or a semver requirement
    /// such as `>=4.0.9, <4.2.0`.
    pub fn matches(&self, requirement: &str) -> bool {
        let req = requirement.trim();
        if req == "*" {
            return true;
        }
        match self {
            FrameworkVersion::Named(n) => n.eq_ignore_ascii_case(req),
            FrameworkVersion::Semver(v) => {
                if let FrameworkVersion::Semver(exact) = FrameworkVersion::parse(req) {
                    if !req.starts_with(['>', '<', '=', '^', '~']) {
                        return *v == exact;
                    }
                }
                semver::VersionReq::parse(req).map(|r| r.matches(v)).unwrap_or(false)
            }
        }
    }
}

impl fmt::Display for FrameworkVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameworkVersion::Semver(v) => write!(f, "{v}"),
            FrameworkVersion::Named(n) => f.write_str(n),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_game_versions() {
        assert_eq!("13.0.3".parse::<GameVersion>().unwrap(), GameVersion::new(13, 0, 3));
        assert_eq!("v13.0".parse::<GameVersion>().unwrap(), GameVersion::new(13, 0, 0));
        assert!("13.x".parse::<GameVersion>().is_err());
        assert!(GameVersion::new(13, 0, 5) > GameVersion::new(13, 0, 4));
    }

    #[test]
    fn parses_framework_tags() {
        assert_eq!(FrameworkVersion::parse("v4.1.4"), FrameworkVersion::Semver(semver::Version::new(4, 1, 4)));
        assert_eq!(FrameworkVersion::parse("1.1"), FrameworkVersion::Semver(semver::Version::new(1, 1, 0)));
        assert_eq!(FrameworkVersion::parse("beta"), FrameworkVersion::Named("beta".into()));
        assert!(FrameworkVersion::parse("beta").compare(&FrameworkVersion::parse("1.0.0")).is_none());
    }

    #[test]
    fn matches_requirements() {
        let v = FrameworkVersion::parse("v4.1.4");
        assert!(v.matches(">=4.0.9"));
        assert!(v.matches("4.1.4"));
        assert!(v.matches("v4.1.4"));
        assert!(!v.matches("4.1.3"));
        assert!(!v.matches("<4.1.0"));
        assert!(FrameworkVersion::parse("beta").matches("beta"));
    }
}
