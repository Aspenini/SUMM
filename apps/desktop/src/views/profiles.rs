//! Profiles: saved sets of enabled mods, optionally tied to an ARCropolis workspace.

use crate::Tone;
use crate::app::{App, Section, ToastLevel, fmt_date};
use crate::ui::{Card, Ui};

fn home() -> std::path::PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(Into::into).unwrap_or_else(|| ".".into())
}

impl App {
    pub fn view_profiles(&mut self) -> Ui {
        if let Some(ui) = self.needs_emulator("profiles", "Profiles") {
            return ui;
        }
        let mut ui = Ui::new("profiles", "Profiles");
        ui.subtitle("Switch between sets of enabled mods. Applying a profile only enables and disables mods; nothing is deleted.");

        ui.heading("New profile from the currently enabled mods");
        let create = ui
            .btn("Create", |a| {
                let name = a.input("profile-name").trim().to_string();
                let ws = a.input("profile-ws").trim().to_string();
                if name.is_empty() {
                    a.toast(ToastLevel::Error, "Enter a profile name");
                    return;
                }
                let ws = (!ws.is_empty()).then_some(ws);
                a.run(
                    "profile-create",
                    move |e| e.create_profile(&name, None, ws),
                    |a, p| {
                        a.toast(ToastLevel::Success, format!("Created {}", p.name));
                        a.inputs.remove("profile-name");
                        a.inputs.remove("profile-ws");
                        a.load_profiles();
                    },
                );
            })
            .primary();
        ui.input("profile-name", "Name", "New profile name", &self.input("profile-name"), vec![]);
        ui.input("profile-ws", "Workspace", "ARCropolis workspace (optional)", &self.input("profile-ws"), vec![create]);
        ui.muted("With a workspace name, applying the profile also writes and activates that ARCropolis workspace.");

        ui.heading("Saved profiles");
        if self.profiles.is_empty() {
            ui.muted("No profiles yet.");
        }
        for p in self.profiles.clone() {
            let names: Vec<String> = p.mod_ids.iter().map(|id| self.mods.iter().find(|m| &m.id == id).map(|m| m.name.clone()).unwrap_or_else(|| "(missing mod)".into())).collect();
            let id = p.id.clone();
            let apply = ui
                .btn("Apply", move |a| {
                    let id = id.clone();
                    a.run(
                        "apply",
                        move |e| e.apply_profile(&id),
                        |a, r| {
                            a.toast(ToastLevel::Success, format!("Profile applied: {} enabled, {} disabled", r.enabled.len(), r.disabled.len()));
                            if let Some(w) = r.workspace_updated {
                                a.toast(ToastLevel::Info, format!("ARCropolis workspace \"{w}\" is now active"));
                            }
                            a.toast_all(ToastLevel::Info, r.warnings);
                            a.load_profiles();
                            a.load_mods();
                        },
                    );
                })
                .primary()
                .enabled(!self.is_busy("apply"));
            let pview = p.clone();
            let save = ui.btn("Save current", move |a| {
                let mut v = pview.clone();
                v.mod_ids = a.mods.iter().filter(|m| m.enabled).map(|m| m.id.clone()).collect();
                a.run(
                    "profile-save",
                    move |e| e.update_profile(v),
                    |a, _| {
                        a.toast(ToastLevel::Success, "Profile updated from the currently enabled mods");
                        a.load_profiles();
                    },
                );
            });
            let id = p.id.clone();
            let copy = ui.btn("Copy export", move |a| {
                let id = id.clone();
                a.run(
                    "export",
                    move |e| e.export_profile(&id),
                    |a, json| {
                        if a.copy_text(json) {
                            a.toast(ToastLevel::Success, "Profile copied to the clipboard");
                        }
                    },
                );
            });
            let id = p.id.clone();
            let export = ui.btn("Export file…", move |a| {
                let Some(path) = rfd::FileDialog::new().set_title("Export profile").set_directory(home()).set_file_name("profile.summ.json").save_file() else { return };
                let id = id.clone();
                a.run(
                    "export-file",
                    move |e| {
                        let json = e.export_profile(&id)?;
                        std::fs::write(&path, json)?;
                        Ok(path)
                    },
                    |a, path| a.toast(ToastLevel::Success, format!("Saved {}", path.display())),
                );
            });
            let id = p.id.clone();
            let name = p.name.clone();
            let delete = ui.btn("Delete…", move |a| {
                let id = id.clone();
                a.ask(format!("Delete the profile {name}?"), "Only the profile is deleted. Mods stay installed and keep their current state.", "Delete", move |a| {
                    let id = id.clone();
                    a.run("profile-delete", move |e| e.delete_profile(&id), |a, _| a.load_profiles());
                });
            });
            ui.card(
                Card::new(format!("{}{}", p.name, if p.active { " (active)" } else { "" }))
                    .muted(format!(
                        "{} mod(s){} · updated {}",
                        p.mod_ids.len(),
                        p.arc_workspace.as_ref().map(|w| format!(" · ARCropolis workspace \"{w}\"")).unwrap_or_default(),
                        fmt_date(p.updated_at)
                    ))
                    .muted(p.description.clone().unwrap_or_default())
                    .muted(names.join(", "))
                    .border_if(p.active, Tone::Accent)
                    .button(apply)
                    .button(save)
                    .button(copy)
                    .button(export)
                    .button(delete),
            );
        }

        ui.heading("Import a profile");
        ui.multiline("import-json", "Paste an exported profile (JSON) here", &self.input("import-json"));
        let import = ui.btn("Import", |a| {
            let json = a.input("import-json");
            a.run(
                "import",
                move |e| e.import_profile(&json),
                |a, r| {
                    a.toast(ToastLevel::Success, format!("Imported {}", r.profile.name));
                    if !r.missing.is_empty() {
                        a.toast(ToastLevel::Info, format!("{} mod(s) from this profile are not installed", r.missing.len()));
                    }
                    a.last_import = Some(r);
                    a.load_profiles();
                },
            );
        });
        let open = ui.btn("Open file…", |a| {
            let Some(path) = rfd::FileDialog::new().set_title("Import profile").add_filter("SUMM profile", &["json"]).pick_file() else { return };
            a.run(
                "import",
                move |e| {
                    let meta = std::fs::metadata(&path)?;
                    if meta.len() > 4 * 1024 * 1024 {
                        return Err(summ_engine::summ_core::SummError::InvalidInput("profile file is too large".into()));
                    }
                    let json = std::fs::read_to_string(&path)?;
                    e.import_profile(&json)
                },
                |a, r| {
                    a.toast(ToastLevel::Success, format!("Imported {}", r.profile.name));
                    a.last_import = Some(r);
                    a.load_profiles();
                },
            );
        });
        ui.buttons(vec![import, open]);

        let missing = self.last_import.clone().map(|r| r.missing).unwrap_or_default();
        if !missing.is_empty() {
            ui.heading("Not installed");
            for m in missing {
                let mut row = Card::row(m.name.clone());
                match m.gb_mod_id {
                    Some(gb) => {
                        let b = ui.btn("Find on GameBanana", move |a| {
                            a.go(Section::Discover);
                            a.open_mod(gb);
                        });
                        row = row.action(b);
                    }
                    None => row = row.muted("not from GameBanana — install it manually"),
                }
                ui.card(row);
            }
        }
        ui
    }
}
