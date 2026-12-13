//! Platform integration: application directories and a snapshot of the host environment
//! used by emulator discovery. The environment is captured in [`HostEnv`] so discovery is
//! deterministic and testable.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use summ_core::{OsKind, Result, SummError};

/// Directories SUMM owns. Nothing outside these (and the emulator SD card the user
/// configures) is ever written.
#[derive(Clone, Debug)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub downloads_dir: PathBuf,
    pub staging_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub thumbnails_dir: PathBuf,
}

impl AppPaths {
    /// Derives all directories from a data root and a cache root.
    pub fn from_roots(data_dir: impl Into<PathBuf>, cache_dir: impl Into<PathBuf>) -> Self {
        let data_dir = data_dir.into();
        let cache_dir = cache_dir.into();
        AppPaths {
            downloads_dir: cache_dir.join("downloads"),
            staging_dir: cache_dir.join("staging"),
            thumbnails_dir: cache_dir.join("thumbnails"),
            logs_dir: data_dir.join("logs"),
            data_dir,
            cache_dir,
        }
    }

    /// Standard per-user locations on desktop operating systems.
    /// A `summ-data` directory next to the executable takes priority (portable mode), mirroring the
    /// portable-mode convention of the emulators SUMM manages.
    #[cfg(not(target_os = "android"))]
    pub fn for_desktop() -> Result<Self> {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let portable = dir.join("summ-data");
                if portable.is_dir() {
                    return Ok(Self::from_roots(portable.clone(), portable.join("cache")));
                }
            }
        }
        if let Ok(custom) = std::env::var("SUMM_DATA_DIR") {
            let p = PathBuf::from(custom);
            return Ok(Self::from_roots(p.clone(), p.join("cache")));
        }
        let data = dirs::data_dir()
            .ok_or_else(|| SummError::Unsupported("no per-user data directory".into()))?
            .join("SUMM");
        let cache = dirs::cache_dir().map(|c| c.join("SUMM")).unwrap_or_else(|| data.join("cache"));
        Ok(Self::from_roots(data, cache))
    }

    pub fn ensure(&self) -> Result<()> {
        for d in [
            &self.data_dir,
            &self.cache_dir,
            &self.downloads_dir,
            &self.staging_dir,
            &self.logs_dir,
            &self.thumbnails_dir,
        ] {
            std::fs::create_dir_all(d)?;
        }
        Ok(())
    }

    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("summ.sqlite3")
    }
}

/// Snapshot of environment facts used to discover emulators.
#[derive(Clone, Debug, Default)]
pub struct HostEnv {
    pub os: Option<OsKind>,
    pub home: Option<PathBuf>,
    pub vars: BTreeMap<String, String>,
    /// Directories searched for executables (PATH plus well-known install folders).
    pub search_dirs: Vec<PathBuf>,
}

impl HostEnv {
    pub fn os(&self) -> OsKind {
        self.os.unwrap_or(OsKind::current())
    }

    /// Captures the current process environment.
    pub fn capture() -> Self {
        let mut vars = BTreeMap::new();
        for key in [
            "APPDATA",
            "LOCALAPPDATA",
            "PROGRAMFILES",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
            "HOME",
            "USERPROFILE",
            "SteamDeck",
            "STEAM_DECK",
            "XDG_CURRENT_DESKTOP",
        ] {
            if let Ok(v) = std::env::var(key) {
                vars.insert(key.to_string(), v);
            }
        }
        let mut search_dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        #[cfg(not(target_os = "android"))]
        let home = dirs::home_dir();
        #[cfg(target_os = "android")]
        let home: Option<PathBuf> = None;
        if let Some(h) = &home {
            search_dirs.push(h.join("Applications"));
            search_dirs.push(h.join(".local/bin"));
            search_dirs.push(h.join("Desktop"));
        }
        HostEnv { os: None, home, vars, search_dirs }
    }

    pub fn var(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(|s| s.as_str()).filter(|s| !s.is_empty())
    }

    /// `XDG_*_HOME` with the XDG specification default, mirroring Eden's
    /// `GetDataDirectory` (src/common/fs/path_util.cpp).
    pub fn xdg_dir(&self, var: &str) -> Option<PathBuf> {
        if let Some(v) = self.var(var) {
            return Some(PathBuf::from(v));
        }
        let home = self.home.as_ref()?;
        Some(match var {
            "XDG_DATA_HOME" => home.join(".local/share"),
            "XDG_CONFIG_HOME" => home.join(".config"),
            "XDG_CACHE_HOME" => home.join(".cache"),
            _ => return None,
        })
    }

    /// Heuristic Steam Deck detection (SteamOS sets `SteamDeck=1` in game mode).
    pub fn is_steam_deck(&self) -> bool {
        self.var("SteamDeck").is_some() || self.var("STEAM_DECK").is_some()
    }
}

/// Opens a URL or path with the desktop's default handler.
#[cfg(not(target_os = "android"))]
pub fn open_external(target: &str) -> Result<()> {
    if !(target.starts_with("https://") || target.starts_with("http://") || Path::new(target).exists()) {
        return Err(SummError::InvalidInput(format!("refusing to open {target:?}")));
    }
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("explorer");
        c.arg(target);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(target);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(target);
        c
    };
    cmd.spawn().map(|_| ()).map_err(SummError::from)
}
