//! Installed mods, install plans and the manual layout editor.

use summ_engine::summ_core::model::*;

use crate::Tone;
use crate::app::{App, Section, ToastLevel, fmt_bytes, fmt_date};
use crate::ui::{Card, Ui};

const SORTS: [&str; 4] = ["Name", "Recently updated", "Size", "Enabled first"];

const TARGETS: [LayoutTarget; 6] = [LayoutTarget::ArcMod, LayoutTarget::SkylinePlugin, LayoutTarget::ExeFs, LayoutTarget::RomFs, LayoutTarget::SdmcRoot, LayoutTarget::Ignore];

fn target_label(t: LayoutTarget) -> &'static str {
    match t {
        LayoutTarget::ArcMod => "ARCropolis mod",
        LayoutTarget::SkylinePlugin => "Plugin",
        LayoutTarget::ExeFs => "ExeFS",
        LayoutTarget::RomFs => "RomFS",
        LayoutTarget::SdmcRoot => "SD card root",
        LayoutTarget::Ignore => "Ignore",
    }
}

/// Asks for a file or folder. Native dialogs block until closed.
pub fn pick_path(folder: bool, title: &str) -> Option<String> {
    let d = rfd::FileDialog::new().set_title(title);
    let p = if folder { d.pick_folder() } else { d.add_filter("Mod archives", &["zip", "7z", "rar"]).add_filter("All files", &["*"]).pick_file() };
    p.map(|p| p.to_string_lossy().into_owned())
}

impl App {
    pub fn set_plan(&mut self, plan: InstallPlanView) {
        self.plan_confirm = false;
        self.plan_layout = plan.layout.clone();
        self.inputs.retain(|k, _| !k.starts_with("folder:") && k != "plan-name");
        self.plan = Some(plan);
    }

    pub fn discard_plan(&mut self) {
        if let Some(p) = self.plan.take() {
            self.engine.discard_plan(&p.plan_id);
        }
    }

    pub fn plan_download(&mut self, id: String) {
        self.run("plan", move |e| e.plan_download(&id), |this, p| this.set_plan(p));
    }

    pub fn plan_local(&mut self, path: String) {
        self.run("plan", move |e| e.plan_local(&path, None), |this, p| this.set_plan(p));
    }

    fn collect_layout(&self) -> Vec<LayoutEntry> {
        self.plan_layout
            .iter()
            .map(|g| {
                let mut g = g.clone();
                if g.target == LayoutTarget::ArcMod {
                    let v = self.input(&format!("folder:{}", g.source)).trim().to_string();
                    if !v.is_empty() {
                        g.destination = v;
                    }
                }
                g
            })
            .collect()
    }

    pub fn view_plan(&mut self) -> Ui {
        let plan = self.plan.clone().expect("plan");
        let mut ui = Ui::new(format!("plan:{}", plan.plan_id), format!("Install {}", plan.title));
        ui.subtitle(format!("{} new, {} replaced, {} removed · {}", plan.create_count, plan.replace_count, plan.remove_count, fmt_bytes(plan.total_bytes)));
        let busy = self.is_busy("install") || self.is_busy("relayout");
        let can_install = plan.create_count + plan.replace_count > 0 && (!plan.requires_confirmation || self.plan_confirm);

        let cancel = ui.btn("Cancel", |a| a.discard_plan());
        ui.header_action(cancel);
        let relayout = ui
            .btn("Apply layout changes", |a| {
                let Some(p) = a.plan.clone() else { return };
                let layout = a.collect_layout();
                let name = a.input("plan-name");
                let name = (!name.trim().is_empty()).then_some(name);
                a.run("relayout", move |e| e.relayout(&p.plan_id, layout, name), |a, p| a.set_plan(p));
            })
            .enabled(!busy);
        ui.header_action(relayout);
        let install = ui
            .btn(if self.is_busy("install") { "Installing…" } else { "Install" }, |a| {
                let Some(p) = a.plan.clone() else { return };
                let confirmed = a.plan_confirm;
                a.run(
                    "install",
                    move |e| e.execute_plan(&p.plan_id, confirmed),
                    |a, (view, warnings)| {
                        a.plan = None;
                        a.toast(ToastLevel::Success, format!("Installed {}", view.name));
                        a.toast_all(ToastLevel::Info, warnings);
                        a.go(Section::Mods);
                    },
                );
            })
            .primary()
            .enabled(can_install && !busy);
        ui.header_action(install);

        ui.input("plan-name", "Name", "Leave empty to keep the suggested name", &self.input("plan-name"), vec![]);
        for w in &plan.warnings {
            ui.text(w.clone(), Tone::Warning);
        }
        if plan.needs_layout_review {
            ui.text("Some content was not recognized. Choose where each highlighted group goes, then apply the layout.", Tone::Warning);
        }
        if !plan.conflicts.is_empty() {
            ui.heading("Conflicts");
            for c in &plan.conflicts {
                let tone = match c.severity {
                    Severity::Error => Tone::Danger,
                    Severity::Warning => Tone::Warning,
                    Severity::Info => Tone::Muted,
                };
                ui.card(Card::new(c.subject.clone()).muted(c.explanation.clone()).border(tone));
            }
        }
        if plan.requires_confirmation {
            ui.check(
                "I understand that files listed above will be replaced (originals are kept and restored on uninstall)",
                self.plan_confirm,
                |a, v| a.plan_confirm = v,
            );
        }

        ui.heading("Layout");
        for (gi, g) in self.plan_layout.clone().into_iter().enumerate() {
            let source = g.source.split_once(':').map(|(_, s)| s.to_string()).unwrap_or(g.source.clone());
            let mut card = Card::new(if source.is_empty() { "(archive root)".to_string() } else { source })
                .badge(format!("{} file(s), {}", g.file_count, fmt_bytes(g.bytes)), Tone::Muted)
                .muted(g.note.clone().unwrap_or_default())
                .border_if(!g.confident, Tone::Warning);
            for target in TARGETS {
                let b = ui
                    .btn(target_label(target), move |a| {
                        if let Some(e) = a.plan_layout.get_mut(gi) {
                            e.target = target;
                            e.confident = true;
                        }
                    })
                    .selected(g.target == target);
                card = card.button(b);
            }
            ui.card(card);
            if g.target == LayoutTarget::ArcMod {
                let key = format!("folder:{}", g.source);
                let value = self.inputs.get(&key).cloned().unwrap_or(g.destination.clone());
                ui.input(&key, "ultimate/mods/", "Folder name", &value, vec![]);
            }
        }

        ui.heading("Files");
        let mut lines: Vec<String> = plan
            .files
            .iter()
            .take(500)
            .map(|f| {
                let action = match f.action {
                    PlanAction::Create => "new    ",
                    PlanAction::Replace => "replace",
                    PlanAction::Remove => "remove ",
                    PlanAction::Skip => "skip   ",
                    _ => "       ",
                };
                format!("{action} {}{}", f.dest, f.reason.as_ref().map(|r| format!("  ({r})")).unwrap_or_default())
            })
            .collect();
        if plan.files.len() > 500 {
            lines.push(format!("… and {} more", plan.files.len() - 500));
        }
        ui.mono(lines.join("\n"), Tone::Normal);
        ui
    }

    pub fn view_mods(&mut self) -> Ui {
        if let Some(ui) = self.needs_emulator("mods", "Installed Mods") {
            return ui;
        }
        let filter = self.input("mod-filter").to_lowercase();
        let mut mods: Vec<InstalledModView> = self.mods.iter().filter(|m| filter.is_empty() || m.name.to_lowercase().contains(&filter)).cloned().collect();
        match self.mod_sort {
            1 => mods.sort_by_key(|m| std::cmp::Reverse(m.updated_at)),
            2 => mods.sort_by_key(|m| std::cmp::Reverse(m.total_bytes)),
            3 => mods.sort_by(|a, b| b.enabled.cmp(&a.enabled).then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))),
            _ => mods.sort_by_key(|m| m.name.to_lowercase()),
        }
        let mut ui = Ui::new("mods", "Installed Mods");
        ui.subtitle(format!("{} installed, {} enabled", self.mods.len(), self.mods.iter().filter(|m| m.enabled).count()));
        ui.page.header_input = Some(("mod-filter".into(), "Filter installed mods".into(), self.input("mod-filter")));

        let from_file = ui.btn("Install from file…", |a| {
            if let Some(p) = pick_path(false, "Install a mod archive") {
                a.plan_local(p);
            }
        });
        ui.header_action(from_file);
        let from_folder = ui.btn("Install folder…", |a| {
            if let Some(p) = pick_path(true, "Install a mod folder") {
                a.plan_local(p);
            }
        });
        ui.header_action(from_folder);
        let updates = ui
            .btn("Check updates", |a| {
                a.run(
                    "updates",
                    |e| e.check_updates(),
                    |a, n| {
                        a.toast(ToastLevel::Info, if n == 0 { "All GameBanana mods are up to date".to_string() } else { format!("{n} update(s) available") });
                        a.load_mods();
                    },
                );
            })
            .enabled(!self.is_busy("updates"));
        ui.header_action(updates);
        let scan = ui.btn("Find manual installs", |a| {
            a.run(
                "unmanaged",
                |e| e.scan_unmanaged(),
                |a, u| {
                    if u.is_empty() {
                        a.toast(ToastLevel::Info, "No manually installed mods found");
                    }
                    a.unmanaged = u;
                },
            )
        });
        ui.header_action(scan);

        let mut sorts = Vec::new();
        for (i, s) in SORTS.iter().enumerate() {
            sorts.push(ui.btn(*s, move |a| a.mod_sort = i).selected(self.mod_sort == i));
        }
        ui.buttons(sorts);

        if !self.conflicts.is_empty() {
            let mut c = Card::new(format!("{} conflict(s)", self.conflicts.len())).border(Tone::Warning);
            for x in self.conflicts.iter().take(8) {
                c = c.muted(format!("{} — {} {}", x.subject, x.mods.join(", "), x.explanation));
            }
            ui.card(c);
        }
        if !self.unmanaged.is_empty() {
            ui.heading("Manually installed content");
            for u in self.unmanaged.clone() {
                let path = u.path.clone();
                let adopt = ui.btn("Add to library", move |a| {
                    let p = path.clone();
                    let gone = path.clone();
                    a.run(
                        "adopt",
                        move |e| e.adopt(&p, None),
                        move |a, _| {
                            a.unmanaged.retain(|x| x.path != gone);
                            a.toast(ToastLevel::Success, "Added to the library");
                        },
                    );
                });
                ui.card(Card::new(u.path.clone()).muted(format!("{} files, {}", u.file_count, fmt_bytes(u.bytes))).action(adopt));
            }
        }
        if mods.is_empty() {
            ui.muted(if self.mods.is_empty() { "No mods installed yet. Find mods in Discover or install an archive from disk." } else { "No mod matches the filter." });
        }
        for m in &mods {
            let id = m.id.clone();
            let id2 = m.id.clone();
            let toggle = ui.on_bool(move |a, v| {
                let id = id.clone();
                a.run("toggle", move |e| e.set_mod_enabled(&id, v), |a, w| a.toast_all(ToastLevel::Info, w));
            });
            let open = ui.on(move |a| {
                a.selected_mod = Some(id2.clone());
                a.mod_files = None;
                let id = id2.clone();
                a.run("relations", move |e| e.relations(&id), |a, r| a.relations = r);
            });
            let selected = self.selected_mod.as_deref() == Some(&m.id);
            ui.card(
                Card::new(m.name.clone())
                    .muted(format!(
                        "{:?} · {} files · {}{}{}",
                        m.kind,
                        m.file_count,
                        fmt_bytes(m.total_bytes),
                        m.version.as_ref().map(|v| format!(" · {v}")).unwrap_or_default(),
                        if m.update_available { " · update available" } else { "" }
                    ))
                    .tone(m.issues.join("; "), Tone::Warning)
                    .switch(m.enabled, toggle)
                    .click(open)
                    .border_if(selected, Tone::Accent),
            );
        }

        if let Some(m) = self.selected_mod.clone().and_then(|id| self.mods.iter().find(|m| m.id == id).cloned()) {
            ui.side();
            self.mod_panel(&mut ui, &m);
        }
        ui
    }

    fn mod_panel(&mut self, ui: &mut Ui, m: &InstalledModView) {
        let id = m.id.clone();
        let mut card = Card::new(m.name.clone())
            .big()
            .muted(format!("{:?} from {:?} · installed {} · updated {}", m.kind, m.origin, fmt_date(m.installed_at), fmt_date(m.updated_at)));
        if !m.arc_folders.is_empty() {
            card = card.muted(format!("Folders: {}", m.arc_folders.join(", ")));
        }
        for i in &m.issues {
            card = card.tone(i.clone(), Tone::Warning);
        }
        if m.update_available {
            let id = id.clone();
            let b = ui
                .btn("Download update", move |a| {
                    let id = id.clone();
                    a.run("download", move |e| e.download_update(&id), |a, d| a.toast(ToastLevel::Info, format!("Downloading {}", d.file_name)));
                })
                .primary();
            card = card.button(b);
        }
        if let Some(gb) = m.gb_mod_id {
            let b = ui.btn("Reinstall / choose file", move |a| {
                a.go(Section::Discover);
                a.open_mod(gb);
            });
            card = card.button(b);
        }
        if let Some(u) = m.gb_profile_url.clone() {
            let b = ui.btn("Open on GameBanana", move |_| {
                let _ = summ_engine::open_external(&u);
            });
            card = card.button(b);
        }
        let idv = id.clone();
        let verify = ui.btn("Verify files", move |a| {
            let id = idv.clone();
            a.run(
                "verify",
                move |e| e.mod_files(&id, true),
                |a, f| {
                    let bad = f.iter().filter(|x| matches!(x.state, FileState::Missing | FileState::Modified)).count();
                    a.toast(
                        if bad == 0 { ToastLevel::Success } else { ToastLevel::Error },
                        if bad == 0 { "All files are intact".to_string() } else { format!("{bad} file(s) missing or changed — reinstall the mod") },
                    );
                    a.mod_files = Some(f);
                },
            );
        });
        card = card.button(verify);
        let idf = id.clone();
        let files = ui.btn("View files", move |a| {
            let id = idf.clone();
            a.run("files", move |e| e.mod_files(&id, false), |a, f| a.mod_files = Some(f));
        });
        card = card.button(files);
        let name = m.name.clone();
        let idu = id.clone();
        let uninstall = ui.btn("Uninstall…", move |a| {
            let id = idu.clone();
            a.ask(
                format!("Uninstall {name}?"),
                "Its files are removed from the SD card. Files of other mods it had replaced are restored. Files you changed after installing are kept in .summ/kept.",
                "Uninstall",
                move |a| {
                    let id = id.clone();
                    a.run(
                        "uninstall",
                        move |e| e.uninstall_mod(&id),
                        |a, w| {
                            a.selected_mod = None;
                            a.toast(ToastLevel::Success, "Uninstalled");
                            a.toast_all(ToastLevel::Info, w);
                        },
                    );
                },
            );
        });
        card = card.button(uninstall);
        let close = ui.btn("Close", |a| {
            a.selected_mod = None;
            a.mod_files = None;
        });
        card = card.button(close);
        ui.card(card);

        if !self.relations.is_empty() {
            ui.heading("Dependencies");
            for r in &self.relations {
                let kind = match r.kind {
                    RelationKind::Requires => "Requires",
                    RelationKind::ConflictsWith => "Conflicts with",
                };
                ui.text(format!("{kind} {} {}", r.target_name, if r.satisfied { "✓" } else { "— missing" }), if r.satisfied { Tone::Normal } else { Tone::Warning });
            }
        }
        if let Some(n) = &m.notes {
            ui.muted(n.clone());
        }
        if let Some(files) = &self.mod_files {
            ui.heading(format!("Files ({})", files.len()));
            let bad = files.iter().any(|f| !matches!(f.state, FileState::Ok | FileState::Stashed));
            let text = files.iter().take(400).map(|f| format!("{:?} {}", f.state, f.path)).collect::<Vec<_>>().join("\n");
            ui.mono(text, if bad { Tone::Warning } else { Tone::Normal });
        }
    }
}
