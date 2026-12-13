//! Validated relative paths used for every storage operation.
//!
//! Storage backends (native filesystem, Android content URIs) never receive raw user or
//! archive supplied paths: they receive a [`StoragePath`], which is guaranteed to be
//! relative, normalized, free of `..`/`.` components, drive letters, NUL bytes and
//! Windows-reserved device names.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Result, SummError};

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct StoragePath(String);

const RESERVED_WINDOWS: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

impl StoragePath {
    /// The storage root.
    pub fn root() -> Self {
        StoragePath(String::new())
    }

    /// Parses and validates a relative path. Accepts `/` or `\` separators.
    pub fn parse(input: &str) -> Result<Self> {
        let mut parts: Vec<&str> = Vec::new();
        if input.contains('\0') {
            return Err(SummError::InvalidPath(format!("{input:?} contains a NUL byte")));
        }
        let unified = input.replace('\\', "/");
        if unified.starts_with('/') {
            return Err(SummError::InvalidPath(format!("{input:?} is absolute")));
        }
        // Reject drive letters and URL-like schemes (`C:`, `sd:`).
        if let Some(first) = unified.split('/').next() {
            if first.contains(':') {
                return Err(SummError::InvalidPath(format!("{input:?} has a drive or scheme prefix")));
            }
        }
        for part in unified.split('/') {
            match part {
                "" | "." => continue,
                ".." => {
                    return Err(SummError::InvalidPath(format!("{input:?} escapes its root")));
                }
                p => {
                    Self::validate_component(p).map_err(|e| {
                        SummError::InvalidPath(format!("{input:?}: {e}"))
                    })?;
                    parts.push(p);
                }
            }
        }
        Ok(StoragePath(parts.join("/")))
    }

    fn validate_component(part: &str) -> std::result::Result<(), String> {
        if part.len() > 255 {
            return Err("component longer than 255 bytes".into());
        }
        if part.chars().any(|c| c.is_control()) {
            return Err("component contains control characters".into());
        }
        if part.chars().any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*' | ':')) {
            return Err(format!("component {part:?} contains a reserved character"));
        }
        if part.ends_with(' ') || (part.ends_with('.') && part != ".") {
            return Err(format!("component {part:?} ends with a space or dot"));
        }
        let stem = part.split('.').next().unwrap_or(part).to_ascii_uppercase();
        if RESERVED_WINDOWS.contains(&stem.as_str()) {
            return Err(format!("component {part:?} is a reserved device name"));
        }
        Ok(())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// Path components.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|s| !s.is_empty())
    }

    pub fn depth(&self) -> usize {
        self.components().count()
    }

    /// Appends a relative path (validated).
    pub fn join(&self, rel: &str) -> Result<Self> {
        let other = StoragePath::parse(rel)?;
        Ok(self.join_path(&other))
    }

    pub fn join_path(&self, other: &StoragePath) -> Self {
        if self.0.is_empty() {
            other.clone()
        } else if other.0.is_empty() {
            self.clone()
        } else {
            StoragePath(format!("{}/{}", self.0, other.0))
        }
    }

    pub fn parent(&self) -> Option<StoragePath> {
        if self.0.is_empty() {
            return None;
        }
        Some(match self.0.rfind('/') {
            Some(idx) => StoragePath(self.0[..idx].to_string()),
            None => StoragePath::root(),
        })
    }

    pub fn file_name(&self) -> Option<&str> {
        if self.0.is_empty() {
            None
        } else {
            Some(self.0.rsplit('/').next().unwrap_or(&self.0))
        }
    }

    pub fn extension(&self) -> Option<String> {
        let name = self.file_name()?;
        let idx = name.rfind('.')?;
        if idx == 0 {
            return None;
        }
        Some(name[idx + 1..].to_ascii_lowercase())
    }

    /// Case-sensitive prefix test on whole components.
    pub fn starts_with(&self, prefix: &StoragePath) -> bool {
        if prefix.0.is_empty() {
            return true;
        }
        self.0 == prefix.0 || self.0.starts_with(&format!("{}/", prefix.0))
    }

    /// Case-insensitive prefix test on whole components.
    pub fn starts_with_ci(&self, prefix: &StoragePath) -> bool {
        if prefix.0.is_empty() {
            return true;
        }
        let a = self.0.to_ascii_lowercase();
        let b = prefix.0.to_ascii_lowercase();
        a == b || a.starts_with(&format!("{b}/"))
    }

    /// Removes `prefix` from this path, if it is a whole-component prefix.
    pub fn strip_prefix(&self, prefix: &StoragePath) -> Option<StoragePath> {
        if prefix.0.is_empty() {
            return Some(self.clone());
        }
        if self.0 == prefix.0 {
            return Some(StoragePath::root());
        }
        self.0
            .strip_prefix(&format!("{}/", prefix.0))
            .map(|rest| StoragePath(rest.to_string()))
    }

    /// Removes the first `n` components.
    pub fn strip_components(&self, n: usize) -> StoragePath {
        StoragePath(self.components().skip(n).collect::<Vec<_>>().join("/"))
    }

    /// Lowercase form for case-insensitive comparisons.
    pub fn to_lowercase(&self) -> String {
        self.0.to_ascii_lowercase()
    }

    /// Converts into a native path under `base`.
    pub fn to_native(&self, base: &std::path::Path) -> std::path::PathBuf {
        let mut out = base.to_path_buf();
        for c in self.components() {
            out.push(c);
        }
        out
    }
}

impl fmt::Display for StoragePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() { f.write_str("/") } else { f.write_str(&self.0) }
    }
}

impl fmt::Debug for StoragePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "StoragePath({:?})", self.0)
    }
}

impl TryFrom<String> for StoragePath {
    type Error = SummError;
    fn try_from(value: String) -> Result<Self> {
        StoragePath::parse(&value)
    }
}

impl TryFrom<&str> for StoragePath {
    type Error = SummError;
    fn try_from(value: &str) -> Result<Self> {
        StoragePath::parse(value)
    }
}

impl From<StoragePath> for String {
    fn from(p: StoragePath) -> String {
        p.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_separators_and_dots() {
        let p = StoragePath::parse("ultimate\\mods/./Mario//body").unwrap();
        assert_eq!(p.as_str(), "ultimate/mods/Mario/body");
    }

    #[test]
    fn rejects_traversal_and_absolute() {
        for bad in ["../x", "a/../../b", "/etc/passwd", "C:/Windows", "sd:/ultimate", "a/\0b", "con.txt", "a/b<c"] {
            assert!(StoragePath::parse(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn parent_and_prefix() {
        let p = StoragePath::parse("a/b/c.nro").unwrap();
        assert_eq!(p.parent().unwrap().as_str(), "a/b");
        assert_eq!(p.extension().as_deref(), Some("nro"));
        let pre = StoragePath::parse("a/b").unwrap();
        assert!(p.starts_with(&pre));
        assert!(!StoragePath::parse("a/bc").unwrap().starts_with(&pre));
        assert_eq!(p.strip_prefix(&pre).unwrap().as_str(), "c.nro");
        assert!(StoragePath::parse("A/B/x").unwrap().starts_with_ci(&pre));
    }
}
