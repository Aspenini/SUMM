//! Diagnostics and sanitized export.

use summ_compatibility::resolve::assess;
use summ_core::model::{DiagItem, DiagLevel, DiagnosticsReport, InstalledState, StorageLocation};
use summ_core::now_unix;
use summ_installer::arcropolis;

use crate::Engine;

fn item(category: &str, title: &str, level: DiagLevel, detail: impl Into<String>) -> DiagItem {
    DiagItem { category: category.into(), title: title.into(), level, detail: detail.into() }
}

/// Removes personal details from text: home directory, user name, e-mail addresses and
/// URL credentials or query strings.
pub fn sanitize(text: &str) -> String {
    let mut out = text.to_string();
    let env = summ_platform::HostEnv::capture();
    if let Some(home) = env.home.as_ref().and_then(|h| h.to_str()).filter(|h| h.len() > 3) {
        for variant in [home.to_string(), home.replace('\\', "/"), home.replace('\\', "\\\\")] {
            out = out.replace(&variant, "~");
        }
    }
    for key in ["USERNAME", "USER", "LOGNAME"] {
        if let Some(u) = env.var(key).filter(|u| u.len() > 2) {
            out = out.replace(&format!("\\{u}\\"), "\\<user>\\").replace(&format!("/{u}/"), "/<user>/");
        }
    }
    // E-mail addresses.
    let mut cleaned = String::with_capacity(out.len());
    for token in out.split_inclusive(char::is_whitespace) {
        let core = token.trim_end();
        if core.contains('@') && core.contains('.') && !core.starts_with('@') && !core.contains("://") {
            cleaned.push_str("<email>");
            cleaned.push_str(&token[core.len()..]);
        } else if let Some(idx) = core.find("://") {
            // Strip credentials and query strings from URLs.
            let (scheme, rest) = core.split_at(idx + 3);
            let rest = rest.rsplit_once('@').map(|(_, r)| r).unwrap_or(rest);
            let rest = rest.split('?').next().unwrap_or(rest);
            cleaned.push_str(scheme);
            cleaned.push_str(rest);
            cleaned.push_str(&token[core.len()..]);
        } else {
            cleaned.push_str(token);
        }
    }
    cleaned
}

impl Engine {
    pub fn diagnostics(&self) -> DiagnosticsReport {
        let mut items = vec![item(
            "app",
            "SUMM",
            DiagLevel::Info,
            format!("Version {} on {} · manifests revision {} ({})", env!("CARGO_PKG_VERSION"), self.os.as_str(), self.manifest_revision(), self.manifest_source()),
        )];
        let active = match self.active() {
            Ok(a) => a,
            Err(e) => {
                items.push(item("emulator", "Emulator", DiagLevel::Error, e.to_string()));
                return self.finish(items);
            }
        };
        let i = &active.install;
        items.push(item(
            "emulator",
            "Emulator",
            DiagLevel::Ok,
            format!(
                "{} {} ({}){}",
                i.display_name,
                i.version.clone().unwrap_or_else(|| "version unknown".into()),
                i.detection_source,
                if i.portable { ", portable" } else { "" }
            ),
        ));
        let location = match &i.sdmc {
            StorageLocation::LocalPath { path } => path.clone(),
            StorageLocation::AndroidTree { tree_uri, sdmc_subpath } => format!("{tree_uri} → {sdmc_subpath}"),
            StorageLocation::Unset => "not set".into(),
        };
        match active.sdmc.check() {
            Ok(s) if s.writable => items.push(item(
                "storage",
                "SD card",
                DiagLevel::Ok,
                format!("{location} is writable{}", s.free_bytes.map(|f| format!(", {} MiB free", f / 1_048_576)).unwrap_or_default()),
            )),
            Ok(s) => items.push(item("storage", "SD card", DiagLevel::Error, format!("{location}: {}", s.message))),
            Err(e) => items.push(item("storage", "SD card", DiagLevel::Error, format!("{location}: {e}"))),
        }
        for n in self.emulator_notes() {
            items.push(item("emulator", "Emulator note", DiagLevel::Info, n));
        }

        let game = self.game_version().ok();
        let game_v = game.as_ref().and_then(|g| g.version.clone()).and_then(|v| v.parse().ok());
        match &game {
            Some(g) if g.version.is_some() => items.push(item("game", "Game version", DiagLevel::Ok, format!("{} — {}", g.version.clone().unwrap_or_default(), g.detail))),
            Some(g) => items.push(item("game", "Game version", DiagLevel::Warning, g.detail.clone())),
            None => {}
        }

        let m = self.manifests();
        match self.framework_status() {
            Ok(list) => {
                let loader = list.iter().any(|f| f.kind == summ_core::model::FrameworkKind::Loader && f.state != InstalledState::NotInstalled);
                for f in &list {
                    let (level, detail) = match f.state {
                        InstalledState::NotInstalled => (DiagLevel::Info, "Not installed".to_string()),
                        InstalledState::Managed => {
                            let v = f.installed_version.clone().unwrap_or_default();
                            let assessed = game_v.map(|g| assess(&m, &f.framework_id, &v, g, &i.backend_id, self.os));
                            match assessed {
                                Some(a) => {
                                    let level = match a.status {
                                        summ_core::model::SupportStatus::Verified | summ_core::model::SupportStatus::ReportedWorking => DiagLevel::Ok,
                                        summ_core::model::SupportStatus::Incompatible => DiagLevel::Error,
                                        _ => DiagLevel::Warning,
                                    };
                                    (level, format!("{v} installed by SUMM — {} for this setup", a.status.label()))
                                }
                                None => (DiagLevel::Info, format!("{v} installed by SUMM")),
                            }
                        }
                        InstalledState::Unmanaged => (DiagLevel::Info, format!("Installed manually{}", f.installed_version.as_ref().map(|v| format!(" (reports {v})")).unwrap_or_default())),
                        InstalledState::Partial => (DiagLevel::Error, format!("Files missing: {}", f.missing_files.join(", "))),
                        InstalledState::Modified => (DiagLevel::Warning, "Files changed outside SUMM".to_string()),
                    };
                    items.push(item("frameworks", &f.name, level, detail));
                }
                let arc = list.iter().find(|f| f.framework_id == "arcropolis").is_some_and(|f| f.state != InstalledState::NotInstalled);
                if arc && !loader {
                    items.push(item("frameworks", "Plugin loader", DiagLevel::Error, "ARCropolis is installed but no plugin loader (Skyline or Ozone) is."));
                }
            }
            Err(e) => items.push(item("frameworks", "Frameworks", DiagLevel::Error, e.to_string())),
        }

        if let Ok(configs) = arcropolis::find_user_configs(active.sdmc.as_ref(), &active.layout.arc_config_dir) {
            if configs.is_empty() {
                items.push(item("frameworks", "ARCropolis configuration", DiagLevel::Info, "Not created yet. It appears after the game has run once with ARCropolis."));
            } else {
                let ws: Vec<String> = configs.iter().filter_map(|c| c.active_workspace(active.sdmc.as_ref()).ok()).collect();
                items.push(item("frameworks", "ARCropolis configuration", DiagLevel::Ok, format!("{} user configuration(s); active workspace: {}", configs.len(), ws.join(", "))));
            }
        }

        match self.mods() {
            Ok(mods) => {
                let enabled = mods.iter().filter(|m| m.enabled).count();
                items.push(item("library", "Installed mods", DiagLevel::Info, format!("{} installed, {enabled} enabled", mods.len())));
                let mut missing = 0;
                let mut checked = 0;
                for m in mods.iter().filter(|m| m.enabled) {
                    if checked > 5000 {
                        break;
                    }
                    if let Ok(files) = self.mod_files(&m.id, false) {
                        checked += files.len();
                        missing += files.iter().filter(|f| f.state == summ_core::model::FileState::Missing).count();
                    }
                }
                if missing > 0 {
                    items.push(item("library", "Missing files", DiagLevel::Warning, format!("{missing} file(s) of enabled mods are missing; reinstall the affected mods.")));
                }
            }
            Err(e) => items.push(item("library", "Library", DiagLevel::Error, e.to_string())),
        }
        if let Ok(c) = self.conflicts() {
            if !c.is_empty() {
                let errors = c.iter().filter(|x| x.severity == summ_core::model::Severity::Error).count();
                items.push(item(
                    "library",
                    "Conflicts",
                    if errors > 0 { DiagLevel::Error } else { DiagLevel::Warning },
                    format!("{} conflict(s) or unmet requirement(s); see Installed Mods.", c.len()),
                ));
            }
        }
        if let Ok(open) = self.db.open_transactions() {
            if !open.is_empty() {
                items.push(item("library", "Interrupted operations", DiagLevel::Error, format!("{} operation(s) could not be rolled back automatically.", open.len())));
            }
        }
        self.finish(items)
    }

    fn finish(&self, mut items: Vec<DiagItem>) -> DiagnosticsReport {
        // Keep each category together, in order of first appearance (stable within one).
        let mut order: Vec<String> = Vec::new();
        for i in &items {
            if !order.contains(&i.category) {
                order.push(i.category.clone());
            }
        }
        items.sort_by_key(|i| order.iter().position(|c| *c == i.category));
        DiagnosticsReport {
            generated_at: now_unix(),
            items,
            runtime_note: "These checks confirm that files are where the emulator expects them. They cannot prove that the game boots with mods; launch the game to confirm."
                .into(),
        }
    }

    /// Plain-text diagnostics without personal information, for bug reports.
    pub fn export_diagnostics(&self) -> String {
        let r = self.diagnostics();
        let mut s = format!("SUMM diagnostics (generated {})\n\n", r.generated_at);
        for i in &r.items {
            s.push_str(&format!("[{:?}] {} / {}: {}\n", i.level, i.category, i.title, i.detail));
        }
        s.push_str(&format!("\n{}\n", r.runtime_note));
        sanitize(&s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_personal_details() {
        let s = sanitize("contact someone@example.com see https://user:pw@host.example/x?token=abc ok");
        assert!(!s.contains("someone@example.com"));
        assert!(!s.contains("pw@"));
        assert!(!s.contains("token"));
        assert!(s.contains("https://host.example/x"));
    }
}
