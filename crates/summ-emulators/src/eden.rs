//! Eden backend.
//!
//! Behaviour derived from Eden's source (git.eden-emu.dev/eden-emu/eden):
//! * Data root: a `user` directory next to the executable (portable, takes priority), else
//!   `%APPDATA%\eden` on Windows and `$XDG_DATA_HOME/eden` on Linux and macOS, with
//!   configuration in `$XDG_CONFIG_HOME/eden` and cache in `$XDG_CACHE_HOME/eden` for
//!   non-portable Linux/macOS installs (src/common/fs/path_util.cpp).
//! * The SD card defaults to `<data>/sdmc` and can be overridden by
//!   `[Data%20Storage] sdmc_directory` in `qt-config.ini`.
//! * LayeredFS mods are read from `sdmc/atmosphere/contents/<TITLE ID>` with an upper-case
//!   title ID (src/core/file_sys/sdmc_factory.cpp, filesystem.cpp).
//! * Android stores data in `getExternalFilesDir()` and exposes it through a
//!   `DocumentsProvider` with authority `<applicationId>.user` and root document `root`
//!   (src/android/app/src/main/java/org/yuzu/yuzu_emu/features/DocumentProvider.kt).

use std::fs;
use std::path::{Path, PathBuf};

use summ_compatibility::EmulatorDef;
use summ_core::model::{EmulatorBackendInfo, EmulatorInstall, GameVersionDetection, StorageLocation};
use summ_core::{GameVersion, OsKind, Result, SMASH_TITLE_ID_HEX, StoragePath, SummError};
use summ_platform::HostEnv;
use summ_storage::{Storage, ops};

use crate::ini::QtIni;
use crate::{AndroidTarget, EmulatorBackend, install_id};

pub struct EdenBackend {
    def: EmulatorDef,
}

#[derive(Clone, Debug)]
struct EdenDirs {
    data: PathBuf,
    config: PathBuf,
    cache: PathBuf,
    portable: bool,
    exe: Option<PathBuf>,
}

impl EdenBackend {
    pub fn new(def: EmulatorDef) -> Self {
        EdenBackend { def }
    }

    fn desktop(&self) -> Option<&summ_compatibility::DesktopDef> {
        self.def.desktop.as_ref()
    }

    fn exe_names(&self, os: OsKind) -> Vec<String> {
        self.desktop().and_then(|d| d.executables.get(os.as_str()).cloned()).unwrap_or_default()
    }

    fn data_dir_name(&self) -> &str {
        self.desktop().map(|d| d.data_dir_name.as_str()).unwrap_or("eden")
    }

    fn portable_name(&self) -> &str {
        self.desktop().map(|d| d.portable_dir_name.as_str()).unwrap_or("user")
    }

    /// Executables found in the search directories and common install locations.
    fn find_executables(&self, env: &HostEnv) -> Vec<PathBuf> {
        let os = env.os();
        let mut dirs = env.search_dirs.clone();
        match os {
            OsKind::Windows => {
                if let Some(l) = env.var("LOCALAPPDATA") {
                    dirs.push(PathBuf::from(l).join("Programs").join("Eden"));
                    dirs.push(PathBuf::from(l).join("Programs").join("eden"));
                    dirs.push(PathBuf::from(l).join("eden"));
                }
                if let Some(p) = env.var("PROGRAMFILES") {
                    dirs.push(PathBuf::from(p).join("Eden"));
                }
            }
            OsKind::Macos => {
                dirs.push(PathBuf::from("/Applications"));
            }
            _ => {
                dirs.push(PathBuf::from("/usr/bin"));
                dirs.push(PathBuf::from("/usr/local/bin"));
                dirs.push(PathBuf::from("/opt/eden"));
            }
        }
        let mut found = Vec::new();
        for d in dirs {
            for name in self.exe_names(os) {
                let p = d.join(&name);
                if p.is_file() && !found.contains(&p) {
                    found.push(p);
                }
            }
        }
        found
    }

    fn global_dirs(&self, env: &HostEnv) -> Option<EdenDirs> {
        let name = self.data_dir_name();
        match env.os() {
            OsKind::Windows => {
                let data = PathBuf::from(env.var("APPDATA")?).join(name);
                Some(EdenDirs { config: data.join("config"), cache: data.join("cache"), data, portable: false, exe: None })
            }
            OsKind::Linux | OsKind::Macos => Some(EdenDirs {
                data: env.xdg_dir("XDG_DATA_HOME")?.join(name),
                config: env.xdg_dir("XDG_CONFIG_HOME")?.join(name),
                cache: env.xdg_dir("XDG_CACHE_HOME")?.join(name),
                portable: false,
                exe: None,
            }),
            OsKind::Android => None,
        }
    }

    fn portable_dirs(&self, exe_dir: &Path, exe: Option<PathBuf>) -> Option<EdenDirs> {
        let data = exe_dir.join(self.portable_name());
        data.is_dir().then(|| EdenDirs { config: data.join("config"), cache: data.join("cache"), data, portable: true, exe })
    }

    fn config_file(&self, dirs: &EdenDirs) -> PathBuf {
        let name = self.desktop().map(|d| d.config_file.as_str()).unwrap_or("qt-config.ini");
        dirs.config.join(name)
    }

    /// SD card directory: `qt-config.ini` override or `<data>/sdmc`.
    fn sdmc_dir(&self, dirs: &EdenDirs) -> (PathBuf, Option<String>) {
        if let Ok(text) = fs::read_to_string(self.config_file(dirs)) {
            let ini = QtIni::parse(&text);
            if let Some(custom) = ini.get_override("Data Storage", "sdmc_directory") {
                return (PathBuf::from(custom), Some(format!("custom SD card directory from {}", self.config_file(dirs).display())));
            }
        }
        (dirs.data.join("sdmc"), None)
    }

    fn version_from_log(&self, dirs: &EdenDirs) -> Option<String> {
        let log = self.desktop().map(|d| d.log_file.clone()).unwrap_or_else(|| "log/eden_log.txt".into());
        let text = fs::read_to_string(dirs.data.join(&log)).ok()?;
        parse_log_version(&text)
    }

    fn build(&self, dirs: EdenDirs, source: &str, env: &HostEnv) -> EmulatorInstall {
        let (sdmc, custom) = self.sdmc_dir(&dirs);
        let mut detection = source.to_string();
        if let Some(c) = custom {
            detection.push_str(&format!("; {c}"));
        }
        let exe = dirs.exe.clone().or_else(|| {
            let exes = self.find_executables(env);
            // Prefer an executable whose portable directory is this data directory.
            exes.iter()
                .find(|e| e.parent().map(|p| p.join(self.portable_name())) == Some(dirs.data.clone()))
                .or_else(|| if dirs.portable { None } else { exes.first() })
                .cloned()
        });
        EmulatorInstall {
            id: install_id("eden", &sdmc.to_string_lossy()),
            backend_id: "eden".into(),
            display_name: if dirs.portable { "Eden (portable)".into() } else { "Eden".into() },
            variant: dirs.portable.then(|| "portable".to_string()),
            version: self.version_from_log(&dirs),
            executable: exe.map(|e| e.to_string_lossy().to_string()),
            data_dir: Some(dirs.data.to_string_lossy().to_string()),
            sdmc: StorageLocation::LocalPath { path: sdmc.to_string_lossy().to_string() },
            portable: dirs.portable,
            detection_source: detection,
            android_package: None,
        }
    }

    fn dirs_for_install(&self, install: &EmulatorInstall) -> Option<EdenDirs> {
        let data = PathBuf::from(install.data_dir.as_ref()?);
        if install.portable || OsKind::current() == OsKind::Windows {
            return Some(EdenDirs { config: data.join("config"), cache: data.join("cache"), data, portable: install.portable, exe: None });
        }
        let env = HostEnv::capture();
        match self.global_dirs(&env) {
            Some(g) if g.data == data => Some(g),
            _ => Some(EdenDirs { config: data.join("config"), cache: data.join("cache"), data, portable: false, exe: None }),
        }
    }
}

/// Extracts the version from Eden's log line `Eden Version: Eden Development Build | v0.2.1-v0.2.1`.
pub fn parse_log_version(text: &str) -> Option<String> {
    let re = regex::Regex::new(r"Eden Version: [^|\r\n]*\|\s*(\S+)").expect("static regex");
    let raw = re.captures(text)?.get(1)?.as_str();
    let ver = regex::Regex::new(r"v?\d+\.\d+(\.\d+)?(-rc\d+)?").expect("static regex");
    Some(ver.find(raw).map(|m| m.as_str().to_string()).unwrap_or_else(|| raw.to_string()))
}

/// Parses Eden's Qt game-list add-on cache (`cache/game_list/<TID>.pv.txt`), which lists
/// installed add-ons, e.g. `Update (13.0.3)`.
pub fn parse_game_list_cache(text: &str) -> Option<GameVersion> {
    let re = regex::Regex::new(r"Update[^(\r\n]*\((\d+\.\d+\.\d+)\)").expect("static regex");
    re.captures_iter(text).filter_map(|c| c.get(1)?.as_str().parse().ok()).max()
}

fn looks_like_sdmc(p: &Path) -> bool {
    ["atmosphere", "Nintendo", "ultimate"].iter().any(|d| p.join(d).is_dir())
}

fn looks_like_eden_data(p: &Path) -> bool {
    ["sdmc", "nand", "config", "keys", "load"].iter().filter(|d| p.join(d).is_dir()).count() >= 2
}

impl EmulatorBackend for EdenBackend {
    fn id(&self) -> &str {
        "eden"
    }

    fn info(&self, os: OsKind) -> EmulatorBackendInfo {
        let mut supported = vec![OsKind::Windows, OsKind::Linux, OsKind::Macos];
        if self.def.android.is_some() {
            supported.push(OsKind::Android);
        }
        EmulatorBackendInfo {
            id: "eden".into(),
            display_name: self.def.name.clone(),
            homepage: self.def.homepage.clone(),
            supported_os: supported,
            android_packages: self.def.android.as_ref().map(|a| a.packages.iter().map(|p| p.package.clone()).collect()).unwrap_or_default(),
            setup_instructions: self.def.instructions_for(os),
            limitations: self.def.limitations_for(os),
        }
    }

    fn discover(&self, env: &HostEnv) -> Vec<EmulatorInstall> {
        if env.os() == OsKind::Android {
            return Vec::new();
        }
        let mut out: Vec<EmulatorInstall> = Vec::new();
        let mut push = |i: EmulatorInstall| {
            if !out.iter().any(|o| o.id == i.id) {
                out.push(i);
            }
        };
        for exe in self.find_executables(env) {
            if let Some(dir) = exe.parent() {
                if let Some(d) = self.portable_dirs(dir, Some(exe.clone())) {
                    push(self.build(d, &format!("portable data next to {}", exe.display()), env));
                }
            }
        }
        if let Some(g) = self.global_dirs(env) {
            if g.data.is_dir() {
                let src = format!("default data directory {}", g.data.display());
                push(self.build(g, &src, env));
            }
        }
        out
    }

    fn from_manual_path(&self, path: &Path, env: &HostEnv) -> Result<EmulatorInstall> {
        if !path.is_dir() {
            if path.is_file() {
                // An executable: use its portable directory or the global one.
                let dir = path.parent().unwrap_or(path);
                if let Some(d) = self.portable_dirs(dir, Some(path.to_path_buf())) {
                    return Ok(self.build(d, "selected executable (portable)", env));
                }
                let mut g = self.global_dirs(env).ok_or_else(|| SummError::NotFound("Eden data directory".into()))?;
                g.exe = Some(path.to_path_buf());
                return Ok(self.build(g, "selected executable", env));
            }
            return Err(SummError::NotFound(format!("{} does not exist", path.display())));
        }
        // Executable directory with a portable `user` folder.
        if let Some(d) = self.portable_dirs(path, None) {
            return Ok(self.build(d, "selected portable directory", env));
        }
        if looks_like_eden_data(path) {
            let d = EdenDirs {
                data: path.to_path_buf(),
                config: path.join("config"),
                cache: path.join("cache"),
                portable: path.file_name().is_some_and(|n| n == self.portable_name()),
                exe: None,
            };
            return Ok(self.build(d, "selected data directory", env));
        }
        if looks_like_sdmc(path) || path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("sdmc")) {
            let data = path.parent().map(Path::to_path_buf);
            return Ok(EmulatorInstall {
                id: install_id("eden", &path.to_string_lossy()),
                backend_id: "eden".into(),
                display_name: "Eden".into(),
                variant: None,
                version: None,
                executable: self.find_executables(env).into_iter().next().map(|e| e.to_string_lossy().to_string()),
                data_dir: data.filter(|d| looks_like_eden_data(d)).map(|d| d.to_string_lossy().to_string()),
                sdmc: StorageLocation::LocalPath { path: path.to_string_lossy().to_string() },
                portable: false,
                detection_source: "selected SD card directory".into(),
                android_package: None,
            });
        }
        Err(SummError::InvalidInput(format!(
            "{} does not look like an Eden data directory, portable 'user' directory or SD card",
            path.display()
        )))
    }

    fn android_targets(&self) -> Vec<AndroidTarget> {
        let Some(a) = &self.def.android else { return Vec::new() };
        a.packages
            .iter()
            .map(|p| AndroidTarget {
                package: p.package.clone(),
                variant: p.variant.clone(),
                documents_authority: format!("{}{}", p.package, a.documents_provider_suffix),
                root_document_id: a.documents_root_id.clone(),
                sdmc_subpath: a.sdmc_subpath.clone(),
            })
            .collect()
    }

    fn from_android_tree(&self, package: &str, tree_uri: &str, version_name: Option<&str>) -> Result<EmulatorInstall> {
        let targets = self.android_targets();
        let target = targets.iter().find(|t| t.package == package);
        let via_provider = target.is_some_and(|t| tree_uri.contains(&format!("content://{}/", t.documents_authority)));
        let sdmc_subpath = match target {
            Some(t) if via_provider => t.sdmc_subpath.clone(),
            // A shared folder chosen by the user: the engine probes whether it is the SD card
            // itself or contains an `sdmc` directory.
            _ => String::new(),
        };
        Ok(EmulatorInstall {
            id: install_id("eden", tree_uri),
            backend_id: "eden".into(),
            display_name: "Eden".into(),
            variant: target.map(|t| t.variant.clone()),
            version: version_name.map(str::to_string),
            executable: None,
            data_dir: None,
            sdmc: StorageLocation::AndroidTree { tree_uri: tree_uri.to_string(), sdmc_subpath },
            portable: false,
            detection_source: if via_provider {
                format!("Eden documents provider ({package})")
            } else {
                "folder selected with the system file picker".into()
            },
            android_package: Some(package.to_string()),
        })
    }

    fn detect_version(&self, install: &EmulatorInstall) -> Option<String> {
        if install.android_package.is_some() {
            return install.version.clone();
        }
        self.dirs_for_install(install).and_then(|d| self.version_from_log(&d))
    }

    fn detect_game_version(&self, install: &EmulatorInstall, data_root: Option<&dyn Storage>) -> GameVersionDetection {
        let rel = self.desktop().map(|d| d.game_list_cache.clone()).unwrap_or_else(|| "cache/game_list".into());
        let file = format!("{SMASH_TITLE_ID_HEX}.pv.txt");
        // Android: read through the granted tree.
        if let Some(root) = data_root {
            let p = StoragePath::parse(&format!("{rel}/{file}")).expect("static path");
            if let Ok(text) = ops::read_to_string(root, &p, 64 * 1024) {
                if let Some(v) = parse_game_list_cache(&text) {
                    return GameVersionDetection {
                        version: Some(v.to_string()),
                        source: "eden_game_list_cache".into(),
                        detail: format!("Read from Eden's game list cache ({p})."),
                    };
                }
            }
            return GameVersionDetection {
                version: None,
                source: "none".into(),
                detail: "Eden on Android does not expose the installed update version; select it manually (shown in Eden under the game's properties).".into(),
            };
        }
        let Some(dirs) = self.dirs_for_install(install) else {
            return GameVersionDetection { version: None, source: "none".into(), detail: "The Eden data directory is unknown.".into() };
        };
        // `cache/game_list` lives under the cache directory, which on Linux/macOS is
        // `$XDG_CACHE_HOME/eden` (so strip the leading `cache/`).
        let cache_rel = rel.strip_prefix("cache/").unwrap_or(&rel);
        let path = dirs.cache.join(cache_rel).join(&file);
        match fs::read_to_string(&path) {
            Ok(text) => match parse_game_list_cache(&text) {
                Some(v) => GameVersionDetection {
                    version: Some(v.to_string()),
                    source: "eden_game_list_cache".into(),
                    detail: format!(
                        "Read from Eden's game list cache ({}). It reflects the newest update Eden listed for the game.",
                        path.display()
                    ),
                },
                None => GameVersionDetection {
                    version: None,
                    source: "none".into(),
                    detail: format!("{} lists no installed update; the base game (13.0.0) or an unlisted update may be installed.", path.display()),
                },
            },
            Err(_) => GameVersionDetection {
                version: None,
                source: "none".into(),
                detail: "Eden has not cached the game's add-on list yet. Open Eden's game list once, or select the version manually.".into(),
            },
        }
    }

    fn launch(&self, install: &EmulatorInstall, game_path: Option<&str>) -> Result<()> {
        if install.android_package.is_some() || OsKind::current() == OsKind::Android {
            return Err(SummError::Unsupported("launch Eden on Android through the app launcher intent".into()));
        }
        let exe = install
            .executable
            .as_ref()
            .ok_or_else(|| SummError::NotFound("the Eden executable is unknown; select it in the emulator settings".into()))?;
        let mut cmd = std::process::Command::new(exe);
        if let Some(dir) = Path::new(exe).parent() {
            cmd.current_dir(dir);
        }
        // Eden's own desktop shortcuts use `-g "<game path>"` (src/yuzu/main_window.cpp).
        if let Some(g) = game_path {
            cmd.arg("-g").arg(g);
        }
        cmd.spawn().map(|_| ()).map_err(|e| SummError::Other(format!("failed to start Eden: {e}")))
    }

    fn notes(&self, install: &EmulatorInstall) -> Vec<String> {
        let mut notes = Vec::new();
        if let StorageLocation::LocalPath { path } = &install.sdmc {
            if let Some(data) = &install.data_dir {
                if !Path::new(path).starts_with(data) {
                    notes.push(format!("Eden is configured to use a custom SD card directory: {path}"));
                }
            }
        }
        if OsKind::current() == OsKind::Linux {
            notes.push("Linux filesystems are case-sensitive: SUMM writes Smash's title ID folder in upper case (01006A800016E000), as Eden expects.".into());
        }
        notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use summ_compatibility::ManifestSet;

    fn backend() -> EdenBackend {
        EdenBackend::new(ManifestSet::bundled().unwrap().emulator("eden").unwrap().clone())
    }

    #[test]
    fn parses_log_and_cache() {
        let log = "[   0.141302] Frontend <Info> yuzu/main_window.cpp:502:MainWindow: Eden Version: Eden Development Build | v0.2.1-v0.2.1\n";
        assert_eq!(parse_log_version(log).as_deref(), Some("v0.2.1"));
        let cache = "Update (13.0.3)\nDLC (1, 2, 3)\n";
        assert_eq!(parse_game_list_cache(cache), Some(GameVersion::new(13, 0, 3)));
    }

    #[test]
    fn discovers_global_and_portable_installs() {
        let tmp = tempfile::tempdir().unwrap();
        let appdata = tmp.path().join("AppData");
        let data = appdata.join("eden");
        fs::create_dir_all(data.join("sdmc/atmosphere")).unwrap();
        fs::create_dir_all(data.join("config")).unwrap();
        fs::create_dir_all(data.join("cache/game_list")).unwrap();
        fs::create_dir_all(data.join("log")).unwrap();
        fs::write(data.join("log/eden_log.txt"), "Eden Version: Eden | v0.2.1-v0.2.1").unwrap();
        fs::write(data.join("cache/game_list/01006A800016E000.pv.txt"), "Update (13.0.5)").unwrap();
        let custom = tmp.path().join("custom_sd");
        fs::create_dir_all(&custom).unwrap();
        fs::write(
            data.join("config/qt-config.ini"),
            format!("[Data%20Storage]\nsdmc_directory\\default=false\nsdmc_directory={}\n", custom.to_string_lossy().replace('\\', "/")),
        )
        .unwrap();
        let portable_root = tmp.path().join("EdenPortable");
        fs::create_dir_all(portable_root.join("user/sdmc")).unwrap();
        fs::write(portable_root.join("eden.exe"), b"").unwrap();

        let mut env = HostEnv::default();
        env.os = Some(OsKind::Windows);
        env.vars.insert("APPDATA".into(), appdata.to_string_lossy().to_string());
        env.search_dirs.push(portable_root.clone());

        let b = backend();
        let found = b.discover(&env);
        assert_eq!(found.len(), 2, "{found:#?}");
        let global = found.iter().find(|i| !i.portable).unwrap();
        assert_eq!(global.version.as_deref(), Some("v0.2.1"));
        match &global.sdmc {
            StorageLocation::LocalPath { path } => assert_eq!(PathBuf::from(path.replace('/', std::path::MAIN_SEPARATOR_STR)), custom),
            other => panic!("unexpected {other:?}"),
        }
        let portable = found.iter().find(|i| i.portable).unwrap();
        assert!(portable.executable.as_ref().unwrap().ends_with("eden.exe"));

        if OsKind::current() == OsKind::Windows {
            let gv = b.detect_game_version(global, None);
            assert_eq!(gv.version.as_deref(), Some("13.0.5"));
        }
    }

    #[test]
    fn android_targets_use_documents_provider() {
        let b = backend();
        let t = b.android_targets();
        assert!(t.iter().any(|t| t.documents_authority == "dev.eden.eden_emulator.user"));
        let inst = b
            .from_android_tree("dev.eden.eden_emulator", "content://dev.eden.eden_emulator.user/tree/root%2F", Some("0.2.1"))
            .unwrap();
        match inst.sdmc {
            StorageLocation::AndroidTree { sdmc_subpath, .. } => assert_eq!(sdmc_subpath, "sdmc"),
            other => panic!("unexpected {other:?}"),
        }
    }
}
