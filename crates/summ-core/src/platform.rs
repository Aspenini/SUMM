use serde::{Deserialize, Serialize};

/// Operating systems SUMM supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum OsKind {
    Windows,
    Linux,
    Macos,
    Android,
}

impl OsKind {
    pub const fn current() -> OsKind {
        if cfg!(target_os = "android") {
            OsKind::Android
        } else if cfg!(target_os = "windows") {
            OsKind::Windows
        } else if cfg!(target_os = "macos") {
            OsKind::Macos
        } else {
            OsKind::Linux
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            OsKind::Windows => "windows",
            OsKind::Linux => "linux",
            OsKind::Macos => "macos",
            OsKind::Android => "android",
        }
    }

    pub fn parse(s: &str) -> Option<OsKind> {
        match s.to_ascii_lowercase().as_str() {
            "windows" => Some(OsKind::Windows),
            "linux" | "steamdeck" => Some(OsKind::Linux),
            "macos" | "osx" | "darwin" => Some(OsKind::Macos),
            "android" => Some(OsKind::Android),
            _ => None,
        }
    }
}
