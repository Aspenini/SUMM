//! Framework manager: status, compatibility-resolved versions and installation.

use summ_engine::summ_core::model::*;

use crate::Tone;
use crate::app::{App, ToastLevel, fmt_bytes, status_tone};
use crate::ui::{Card, Ui};

pub fn support_label(s: SupportStatus) -> &'static str {
    match s {
        SupportStatus::Verified => "Verified",
        SupportStatus::ReportedWorking => "Reported working",
        SupportStatus::Experimental => "Experimental",
        SupportStatus::Incompatible => "Incompatible",
        SupportStatus::Unknown => "Unknown",
    }
}

pub fn state_label(s: InstalledState) -> &'static str {
    match s {
        InstalledState::NotInstalled => "Not installed",
        InstalledState::Managed => "Installed by SUMM",
        InstalledState::Unmanaged => "Installed manually",
        InstalledState::Partial => "Incomplete",
        InstalledState::Modified => "Changed outside SUMM",
    }
}

impl App {
    pub fn install_resolved(&mut self) {
        let Some(r) = self.resolved.clone() else { return };
        let replace = self.replace_manual;
        self.run(
            "fw-install",
            move |e| e.install_frameworks(r.selections, replace),
            |a, w| {
                a.toast(ToastLevel::Success, "Frameworks installed");
                a.toast_all(ToastLevel::Info, w);
                a.load_frameworks();
            },
        );
    }

    /// The candidate list with version choice (advanced mode). Shared with the setup wizard.
    pub fn candidates(&mut self, ui: &mut Ui) {
        let Some(r) = self.resolved.clone() else {
            ui.muted(if self.is_busy("resolve") { "Checking compatibility…" } else { "Compatibility not checked yet." });
            return;
        };
        let advanced = self.fw_mode == SetupMode::Advanced;
        ui.muted(format!(
            "Smash {} · {} {} · {:?} · manifest revision {}",
            r.game_version,
            r.emulator_backend,
            r.emulator_version.clone().unwrap_or_else(|| "(version unknown)".into()),
            r.os,
            r.manifest_revision
        ));
        for b in &r.blocking_issues {
            ui.text(b.clone(), Tone::Danger);
        }
        for w in &r.warnings {
            ui.text(w.clone(), Tone::Warning);
        }
        for c in &r.selections {
            let fid = c.framework_id.clone();
            let mut card = Card::new(format!("{} {}", c.name, c.version))
                .badge(support_label(c.status), status_tone(c.status))
                .muted(format!("{} · {}", c.asset_name, fmt_bytes(c.size)));
            for n in &c.notes {
                card = card.muted(n.clone());
            }
            if c.sha256.is_none() {
                card = card.tone("No pinned checksum — SUMM will not install this release.", Tone::Danger);
            }
            for (k, url) in c.evidence.iter().enumerate() {
                let u = url.clone();
                let b = ui.btn(if k == 0 { "Evidence".to_string() } else { format!("Evidence {}", k + 1) }, move |_| {
                    let _ = summ_engine::open_external(&u);
                });
                card = card.button(b);
            }
            if advanced && !c.recommended {
                let fid = fid.clone();
                let b = ui.btn("Remove", move |a| {
                    a.fw_extra.retain(|x| x != &fid);
                    a.fw_choice.remove(&fid);
                    a.load_resolved();
                });
                card = card.action(b);
            }
            ui.card(card);
            if advanced {
                let mut all = vec![c.clone()];
                all.extend(r.alternatives.iter().filter(|a| a.framework_id == c.framework_id && a.version != c.version).cloned());
                let options: Vec<String> = all.iter().map(|a| format!("{} ({}){}", a.version, support_label(a.status), if a.sha256.is_none() { " — no checksum" } else { "" })).collect();
                let versions: Vec<String> = all.iter().map(|a| a.version.clone()).collect();
                ui.choice(&format!("{} version", c.name), options, Some(0), move |a, i| {
                    if let Some(v) = versions.get(i) {
                        a.fw_choice.insert(fid.clone(), v.clone());
                        a.load_resolved();
                    }
                });
            }
        }
        if advanced {
            // Optional frameworks not selected yet.
            let mut optional: Vec<FrameworkCandidate> = r.alternatives.iter().filter(|a| !r.selections.iter().any(|s| s.framework_id == a.framework_id)).cloned().collect();
            optional.dedup_by(|a, b| a.framework_id == b.framework_id);
            for o in optional {
                let fid = o.framework_id.clone();
                let add = ui.btn("Add", move |a| {
                    if !a.fw_extra.contains(&fid) {
                        a.fw_extra.push(fid.clone());
                    }
                    a.load_resolved();
                });
                ui.card(Card::row(format!("Add {}", o.name)).badge(support_label(o.status), status_tone(o.status)).action(add));
            }
        }
        let manual = self.frameworks.iter().any(|f| f.state == InstalledState::Unmanaged);
        if manual {
            ui.check(
                "Replace manually installed framework files (they are moved to .summ/replaced, not deleted)",
                self.replace_manual,
                |a, v| a.replace_manual = v,
            );
        }
        let can_install = r.blocking_issues.is_empty() && !r.selections.is_empty() && self.setup.storage_ok && (!manual || self.replace_manual);
        let busy = self.is_busy("fw-install");
        let install = ui.btn(if busy { "Installing…" } else { "Install selected frameworks" }, |a| a.install_resolved()).primary().enabled(can_install && !busy);
        ui.buttons(vec![install]);
    }

    pub fn view_frameworks(&mut self) -> Ui {
        if let Some(mut ui) = self.needs_emulator("frameworks", "Frameworks") {
            self.framework_options(&mut ui);
            return ui;
        }
        let mut ui = Ui::new("frameworks", "Frameworks");
        let mode = self.fw_mode;
        let auto = ui
            .btn("Automatic", |a| {
                a.fw_mode = SetupMode::Automatic;
                a.fw_choice.clear();
                a.fw_extra.clear();
                a.load_resolved();
            })
            .selected(mode == SetupMode::Automatic);
        ui.header_action(auto);
        let adv = ui
            .btn("Advanced", |a| {
                a.fw_mode = SetupMode::Advanced;
                a.load_resolved();
            })
            .selected(mode == SetupMode::Advanced);
        ui.header_action(adv);

        ui.muted("ARCropolis loads mods from ultimate/mods and needs a code loader (Skyline or Ozone). Versions come from SUMM's compatibility manifest; newer releases are not assumed to work.");
        ui.heading("On this SD card");
        for f in self.frameworks.clone() {
            let tone = match f.state {
                InstalledState::Managed => Tone::Success,
                InstalledState::NotInstalled => Tone::Muted,
                InstalledState::Unmanaged => Tone::Info,
                _ => Tone::Warning,
            };
            let mut card = Card::new(format!("{}{}", f.name, f.installed_version.as_ref().map(|v| format!(" {v}")).unwrap_or_default())).badge(state_label(f.state), tone);
            for n in &f.notes {
                card = card.muted(n.clone());
            }
            if !f.missing_files.is_empty() {
                card = card.tone(format!("Missing: {}", f.missing_files.join(", ")), Tone::Warning);
            }
            if matches!(f.state, InstalledState::Partial | InstalledState::Modified) {
                let id = f.framework_id.clone();
                let b = ui.btn("Repair", move |a| {
                    let id = id.clone();
                    a.run(
                        "fw-repair",
                        move |e| e.repair_framework(&id),
                        |a, w| {
                            a.toast(ToastLevel::Success, "Repaired");
                            a.toast_all(ToastLevel::Info, w);
                        },
                    );
                });
                card = card.action(b);
            }
            if matches!(f.state, InstalledState::Managed | InstalledState::Partial | InstalledState::Modified) {
                let id = f.framework_id.clone();
                let name = f.name.clone();
                let b = ui.btn("Uninstall…", move |a| {
                    let id = id.clone();
                    a.ask(
                        format!("Uninstall {name}?"),
                        "SUMM removes the files it installed for this framework. Mods that need it stop loading until it is installed again.",
                        "Uninstall",
                        move |a| {
                            let id = id.clone();
                            a.run(
                                "fw-uninstall",
                                move |e| e.uninstall_framework(&id),
                                |a, w| {
                                    a.toast(ToastLevel::Success, "Uninstalled");
                                    a.toast_all(ToastLevel::Info, w);
                                },
                            );
                        },
                    );
                });
                card = card.action(b);
            }
            ui.card(card);
        }
        ui.heading("Recommended for your setup");
        self.candidates(&mut ui);
        self.framework_options(&mut ui);
        ui
    }
}
