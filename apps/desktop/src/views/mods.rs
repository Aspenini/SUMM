//! Installed mods, install plans and the manual layout editor.

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputState};
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use summ_engine::summ_core::model::*;

use crate::app::{SummApp, ToastLevel, card, fmt_bytes, fmt_date, header, muted, small_button};

const SORTS: [&str; 4] = ["Name", "Recently updated", "Size", "Enabled first"];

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

impl SummApp {
    pub fn set_plan(&mut self, plan: InstallPlanView, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.plan_confirm = false;
        self.plan_layout = plan.layout.clone();
        self.plan_folders.clear();
        let _ = window;
        self.plan = Some(plan);
        cx.notify();
    }

    pub fn discard_plan(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.plan.take() {
            self.engine.discard_plan(&p.plan_id);
        }
        self.plan_folders.clear();
        cx.notify();
    }

    pub fn plan_download(&mut self, id: String, cx: &mut Context<Self>) {
        self.run("plan", cx, move |e| e.plan_download(&id), |this, p, cx| this.set_plan(p, None, cx));
    }

    fn folder_input(&mut self, key: &str, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(e) = self.plan_folders.get(key) {
            return e.clone();
        }
        let initial = initial.to_string();
        let e = cx.new(|cx| InputState::new(window, cx).default_value(initial).placeholder("Folder name"));
        self.plan_folders.insert(key.to_string(), e.clone());
        e
    }

    fn collect_layout(&self, cx: &App) -> Vec<LayoutEntry> {
        self.plan_layout
            .iter()
            .map(|g| {
                let mut g = g.clone();
                if g.target == LayoutTarget::ArcMod {
                    if let Some(input) = self.plan_folders.get(&g.source) {
                        let v = input.read(cx).value().trim().to_string();
                        if !v.is_empty() {
                            g.destination = v;
                        }
                    }
                }
                g
            })
            .collect()
    }

    pub fn render_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let plan = self.plan.clone().expect("plan");
        let t = cx.theme().clone();
        let mut groups = v_flex().gap_2();
        for (gi, g) in self.plan_layout.clone().iter().enumerate() {
            let mut targets = h_flex().gap_1().flex_wrap();
            for (ti, target) in [LayoutTarget::ArcMod, LayoutTarget::SkylinePlugin, LayoutTarget::ExeFs, LayoutTarget::RomFs, LayoutTarget::SdmcRoot, LayoutTarget::Ignore]
                .into_iter()
                .enumerate()
            {
                let selected = g.target == target;
                targets = targets.child(
                    Button::new(SharedString::from(format!("tgt-{gi}-{ti}")))
                        .xsmall()
                        .when(!selected, |b| b.ghost())
                        .selected(selected)
                        .label(target_label(target))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(e) = this.plan_layout.get_mut(gi) {
                                e.target = target;
                                e.confident = true;
                            }
                            cx.notify();
                        })),
                );
            }
            let folder = (g.target == LayoutTarget::ArcMod).then(|| self.folder_input(&g.source, &g.destination, window, cx));
            let source = g.source.split_once(':').map(|(_, s)| s.to_string()).unwrap_or(g.source.clone());
            groups = groups.child(
                card(cx)
                    .when(!g.confident, |c| c.border_color(t.warning))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(if source.is_empty() { "(archive root)".to_string() } else { source }))
                            .child(muted(format!("{} file(s), {}", g.file_count, fmt_bytes(g.bytes)), cx)),
                    )
                    .when_some(g.note.clone(), |c, n| c.child(muted(n, cx)))
                    .child(targets)
                    .when_some(folder, |c, f| c.child(h_flex().gap_2().child(muted("ultimate/mods/", cx)).child(div().w(px(300.)).child(Input::new(&f))))),
            );
        }

        let mut conflicts = v_flex().gap_1();
        for c in &plan.conflicts {
            let color = match c.severity {
                Severity::Error => t.danger,
                Severity::Warning => t.warning,
                Severity::Info => t.muted_foreground,
            };
            conflicts = conflicts.child(
                v_flex()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(color)
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(c.subject.clone()))
                    .child(muted(c.explanation.clone(), cx)),
            );
        }
        let files = v_flex()
            .id("plan-files")
            .max_h(px(260.))
            .overflow_y_scroll()
            .text_xs()
            .font_family("monospace")
            .children(plan.files.iter().take(500).map(|f| {
                let action = match f.action {
                    PlanAction::Create => "new    ",
                    PlanAction::Replace => "replace",
                    PlanAction::Remove => "remove ",
                    PlanAction::Skip => "skip   ",
                    _ => "       ",
                };
                div().child(format!("{action} {}{}", f.dest, f.reason.as_ref().map(|r| format!("  ({r})")).unwrap_or_default()))
            }))
            .when(plan.files.len() > 500, |d| d.child(format!("… and {} more", plan.files.len() - 500)));

        let can_install = plan.create_count + plan.replace_count > 0 && (!plan.requires_confirmation || self.plan_confirm);
        let busy = self.is_busy("install") || self.is_busy("relayout");
        v_flex()
            .size_full()
            .child(header(
                &format!("Install {}", plan.title),
                Some(format!(
                    "{} new, {} replaced, {} removed · {}",
                    plan.create_count,
                    plan.replace_count,
                    plan.remove_count,
                    fmt_bytes(plan.total_bytes)
                )),
                vec![
                    small_button("plan-cancel", "Cancel").on_click(cx.listener(|this, _, _, cx| this.discard_plan(cx))).into_any_element(),
                    small_button("plan-relayout", "Apply layout changes")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let Some(p) = this.plan.clone() else { return };
                            let layout = this.collect_layout(cx);
                            let name = this.plan_name.read(cx).value().to_string();
                            let name = (!name.trim().is_empty()).then_some(name);
                            this.run("relayout", cx, move |e| e.relayout(&p.plan_id, layout, name), |this, p, cx| this.set_plan(p, None, cx));
                        }))
                        .into_any_element(),
                    Button::new("plan-install")
                        .small()
                        .primary()
                        .label("Install")
                        .disabled(!can_install || busy)
                        .loading(self.is_busy("install"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let Some(p) = this.plan.clone() else { return };
                            let confirmed = this.plan_confirm;
                            this.run(
                                "install",
                                cx,
                                move |e| e.execute_plan(&p.plan_id, confirmed),
                                |this, (view, warnings), cx| {
                                    this.plan = None;
                                    this.plan_folders.clear();
                                    this.toast(ToastLevel::Success, format!("Installed {}", view.name));
                                    this.toast_all(ToastLevel::Info, warnings);
                                    this.go(crate::app::Section::Mods, cx);
                                },
                            );
                        }))
                        .into_any_element(),
                ],
                cx,
            ))
            .child(
                v_flex()
                    .id("plan-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_6()
                    .py_4()
                    .gap_3()
                    .child(h_flex().gap_2().child(muted("Name", cx)).child(div().w(px(360.)).child(Input::new(&self.plan_name))).child(muted("(leave empty to keep)", cx)))
                    .children(plan.warnings.iter().map(|w| div().text_sm().text_color(t.warning).child(w.clone())))
                    .when(plan.needs_layout_review, |d| {
                        d.child(div().text_sm().text_color(t.warning).child("Some content was not recognized. Choose where each highlighted group goes, then apply the layout."))
                    })
                    .when(!plan.conflicts.is_empty(), |d| d.child(div().font_weight(FontWeight::SEMIBOLD).child("Conflicts")).child(conflicts))
                    .when(plan.requires_confirmation, |d| {
                        d.child(
                            Checkbox::new("plan-confirm")
                                .checked(self.plan_confirm)
                                .label("I understand that files listed above will be replaced (originals are kept and restored on uninstall)")
                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                    this.plan_confirm = *v;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Layout"))
                    .child(groups)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Files"))
                    .child(files),
            ).into_any_element()
    }

    pub fn render_mods(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.setup.emulator.is_none() {
            return v_flex().size_full().child(header("Installed Mods", None, vec![], cx)).child(div().p_6().child(muted("Choose an emulator in Emulator Setup first.", cx))).into_any_element();
        }
        let filter = self.mod_filter.read(cx).value().to_lowercase();
        let mut mods: Vec<InstalledModView> = self.mods.iter().filter(|m| filter.is_empty() || m.name.to_lowercase().contains(&filter)).cloned().collect();
        match self.mod_sort {
            1 => mods.sort_by_key(|m| std::cmp::Reverse(m.updated_at)),
            2 => mods.sort_by_key(|m| std::cmp::Reverse(m.total_bytes)),
            3 => mods.sort_by(|a, b| b.enabled.cmp(&a.enabled).then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))),
            _ => mods.sort_by_key(|m| m.name.to_lowercase()),
        }
        let t = cx.theme().clone();
        let mut sorts = h_flex().gap_1();
        for (i, s) in SORTS.iter().enumerate() {
            sorts = sorts.child(
                Button::new(("sort", i)).xsmall().when(self.mod_sort != i, |b| b.ghost()).selected(self.mod_sort == i).label(*s).on_click(cx.listener(move |this, _, _, cx| {
                    this.mod_sort = i;
                    cx.notify();
                })),
            );
        }
        let mut list = v_flex().gap_1();
        for (i, m) in mods.iter().enumerate() {
            let id = m.id.clone();
            let id2 = m.id.clone();
            let selected = self.selected_mod.as_deref() == Some(&m.id);
            let enabled = m.enabled;
            list = list.child(
                h_flex()
                    .id(("mod-row", i))
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .when(selected, |d| d.bg(t.accent))
                    .hover(|d| d.bg(t.list_hover))
                    .child(Switch::new(("mod-enabled", i)).checked(enabled).on_click(cx.listener(move |this, v: &bool, _, cx| {
                        let id = id.clone();
                        let v = *v;
                        this.run("toggle", cx, move |e| e.set_mod_enabled(&id, v), |this, w, _| this.toast_all(ToastLevel::Info, w));
                    })))
                    .child(
                        Button::new(("mod-open", i))
                            .ghost()
                            .flex_1()
                            .justify_start()
                            .h_auto()
                            .py_1()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_mod = Some(id2.clone());
                                this.mod_files = None;
                                let id = id2.clone();
                                this.run("relations", cx, move |e| e.relations(&id), |this, r, _| this.relations = r);
                            }))
                            .child(
                                v_flex()
                                    .items_start()
                                    .child(div().font_weight(FontWeight::MEDIUM).child(m.name.clone()))
                                    .child(div().text_xs().text_color(t.muted_foreground).child(format!(
                                        "{:?} · {} files · {}{}{}",
                                        m.kind,
                                        m.file_count,
                                        fmt_bytes(m.total_bytes),
                                        m.version.as_ref().map(|v| format!(" · {v}")).unwrap_or_default(),
                                        if m.update_available { " · update available" } else { "" }
                                    ))),
                            ),
                    )
                    .when(!m.issues.is_empty(), |d| d.child(div().text_xs().text_color(t.warning).child(m.issues.join("; ")))),
            );
        }

        let conflicts = self.conflicts.clone();
        let detail = self.selected_mod.clone().and_then(|id| self.mods.iter().find(|m| m.id == id).cloned()).map(|m| self.render_mod_panel(&m, cx).into_any_element());
        v_flex()
            .size_full()
            .child(header(
                "Installed Mods",
                Some(format!("{} installed, {} enabled", self.mods.len(), self.mods.iter().filter(|m| m.enabled).count())),
                vec![
                    div().w(px(240.)).child(Input::new(&self.mod_filter)).into_any_element(),
                    small_button("import-archive", "Install from file…")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Install".into()) });
                            this.after_pick(rx, cx, |this, path, cx| {
                                this.run("plan", cx, move |e| e.plan_local(&path, None), |this, p, cx| this.set_plan(p, None, cx));
                            });
                        }))
                        .into_any_element(),
                    small_button("import-folder", "Install folder…")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Install".into()) });
                            this.after_pick(rx, cx, |this, path, cx| {
                                this.run("plan", cx, move |e| e.plan_local(&path, None), |this, p, cx| this.set_plan(p, None, cx));
                            });
                        }))
                        .into_any_element(),
                    small_button("check-updates", "Check updates")
                        .disabled(self.is_busy("updates"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run(
                                "updates",
                                cx,
                                |e| e.check_updates(),
                                |this, n, cx| {
                                    this.toast(ToastLevel::Info, if n == 0 { "All GameBanana mods are up to date".to_string() } else { format!("{n} update(s) available") });
                                    this.load_mods(cx);
                                },
                            );
                        }))
                        .into_any_element(),
                    small_button("scan-unmanaged", "Find manual installs")
                        .on_click(cx.listener(|this, _, _, cx| this.run("unmanaged", cx, |e| e.scan_unmanaged(), |this, u, _| {
                            if u.is_empty() {
                                this.toast(ToastLevel::Info, "No manually installed mods found");
                            }
                            this.unmanaged = u;
                        })))
                        .into_any_element(),
                ],
                cx,
            ))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        v_flex()
                            .id("mods-scroll")
                            .flex_1()
                            .h_full()
                            .overflow_y_scroll()
                            .px_6()
                            .py_4()
                            .gap_3()
                            .child(sorts)
                            .when(!conflicts.is_empty(), |d| {
                                d.child(
                                    card(cx)
                                        .border_color(t.warning)
                                        .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} conflict(s)", conflicts.len())))
                                        .children(conflicts.iter().take(8).map(|c| muted(format!("{} — {} {}", c.subject, c.mods.join(", "), c.explanation), cx))),
                                )
                            })
                            .when(!self.unmanaged.is_empty(), |d| {
                                let mut c = card(cx).child(div().font_weight(FontWeight::SEMIBOLD).child("Manually installed content"));
                                for (i, u) in self.unmanaged.clone().into_iter().enumerate() {
                                    let path = u.path.clone();
                                    c = c.child(
                                        h_flex()
                                            .gap_2()
                                            .child(div().flex_1().text_sm().child(format!("{} ({} files, {})", u.path, u.file_count, fmt_bytes(u.bytes))))
                                            .child(small_button(SharedString::from(format!("adopt-{i}")), "Add to library").on_click(cx.listener(move |this, _, _, cx| {
                                                let p = path.clone();
                                                let gone = path.clone();
                                                this.run("adopt", cx, move |e| e.adopt(&p, None), move |this, _, _| {
                                                    this.unmanaged.retain(|x| x.path != gone);
                                                    this.toast(ToastLevel::Success, "Added to the library");
                                                });
                                            }))),
                                    );
                                }
                                d.child(c)
                            })
                            .when(mods.is_empty(), |d| d.child(muted("No mods installed yet. Find mods in Discover or install an archive from disk.", cx)))
                            .child(list),
                    )
                    .when_some(detail, |d, p| d.child(p)),
            )
            .into_any_element()
    }

    fn render_mod_panel(&mut self, m: &InstalledModView, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let id = m.id.clone();
        let gb = m.gb_mod_id;
        let url = m.gb_profile_url.clone();
        let files = self.mod_files.clone();
        let mut rels = v_flex().gap_1();
        for r in &self.relations {
            let kind = match r.kind {
                RelationKind::Requires => "Requires",
                RelationKind::ConflictsWith => "Conflicts with",
            };
            rels = rels.child(
                div()
                    .text_sm()
                    .text_color(if r.satisfied { t.foreground } else { t.warning })
                    .child(format!("{kind} {} {}", r.target_name, if r.satisfied { "✓" } else { "— missing" })),
            );
        }
        let (id_a, id_b, id_c, id_d) = (id.clone(), id.clone(), id.clone(), id.clone());
        v_flex()
            .id("mod-panel")
            .w(px(380.))
            .h_full()
            .flex_shrink_0()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(t.border)
            .p_4()
            .gap_3()
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(m.name.clone()))
            .child(muted(
                format!(
                    "{:?} from {:?} · installed {} · updated {}",
                    m.kind,
                    m.origin,
                    fmt_date(m.installed_at),
                    fmt_date(m.updated_at)
                ),
                cx,
            ))
            .when(!m.arc_folders.is_empty(), |d| d.child(muted(format!("Folders: {}", m.arc_folders.join(", ")), cx)))
            .children(m.issues.iter().map(|i| div().text_sm().text_color(t.warning).child(i.clone())))
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .when(m.update_available, |d| {
                        d.child(Button::new("mod-update").small().primary().label("Download update").on_click(cx.listener(move |this, _, _, cx| {
                            let id = id_a.clone();
                            this.run("download", cx, move |e| e.download_update(&id), |this, d, _| this.toast(ToastLevel::Info, format!("Downloading {}", d.file_name)));
                        })))
                    })
                    .when_some(gb, |d, gb| {
                        d.child(small_button("mod-reinstall", "Reinstall / choose file").on_click(cx.listener(move |this, _, _, cx| {
                            this.go(crate::app::Section::Discover, cx);
                            this.open_mod(gb, cx);
                        })))
                    })
                    .when_some(url, |d, u| d.child(small_button("mod-gb", "Open on GameBanana").on_click(move |_, _, cx| cx.open_url(&u))))
                    .child(small_button("mod-verify", "Verify files").on_click(cx.listener(move |this, _, _, cx| {
                        let id = id_b.clone();
                        this.run("verify", cx, move |e| e.mod_files(&id, true), |this, f, _| {
                            let bad = f.iter().filter(|x| matches!(x.state, FileState::Missing | FileState::Modified)).count();
                            this.toast(if bad == 0 { ToastLevel::Success } else { ToastLevel::Error }, if bad == 0 { "All files are intact".to_string() } else { format!("{bad} file(s) missing or changed — reinstall the mod") });
                            this.mod_files = Some(f);
                        });
                    })))
                    .child(small_button("mod-files", "View files").on_click(cx.listener(move |this, _, _, cx| {
                        let id = id_c.clone();
                        this.run("files", cx, move |e| e.mod_files(&id, false), |this, f, _| this.mod_files = Some(f));
                    })))
                    .child(Button::new("mod-uninstall").small().danger().label("Uninstall").on_click(cx.listener(move |this, _, window, cx| {
                        let id = id_d.clone();
                        let name = this.mods.iter().find(|m| m.id == id).map(|m| m.name.clone()).unwrap_or_default();
                        let entity = cx.entity();
                        use gpui_component::WindowExt;
                        window.open_dialog(cx, move |dialog, _, _| {
                            let id = id.clone();
                            let entity = entity.clone();
                            dialog
                                .title(format!("Uninstall {name}?"))
                                .child("Its files are removed from the SD card. Files of other mods it had replaced are restored.")
                                .confirm()
                                .on_ok(move |_, _, cx| {
                                    let id = id.clone();
                                    entity.update(cx, |this, cx| {
                                        this.run("uninstall", cx, move |e| e.uninstall_mod(&id), |this, w, _| {
                                            this.selected_mod = None;
                                            this.toast(ToastLevel::Success, "Uninstalled");
                                            this.toast_all(ToastLevel::Info, w);
                                        });
                                    });
                                    true
                                })
                        });
                    }))),
            )
            .when(!self.relations.is_empty(), |d| d.child(div().font_weight(FontWeight::SEMIBOLD).child("Dependencies")).child(rels))
            .when_some(m.notes.clone(), |d, n| d.child(muted(n, cx)))
            .when_some(files, |d, files| {
                d.child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Files ({})", files.len()))).child(
                    v_flex().text_xs().font_family("monospace").children(files.iter().take(400).map(|f| {
                        let color = match f.state {
                            FileState::Ok => t.foreground,
                            FileState::Stashed => t.muted_foreground,
                            _ => t.danger,
                        };
                        div().text_color(color).child(format!("{:?} {}", f.state, f.path))
                    })),
                )
            }).into_any_element()
    }

    /// Waits for a path picker and runs `then` with the chosen path.
    pub fn after_pick(
        &mut self,
        rx: futures::channel::oneshot::Receiver<anyhow::Result<Option<Vec<std::path::PathBuf>>>>,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, String, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| then(this, p.to_string_lossy().into_owned(), cx));
                }
            }
        })
        .detach();
    }
}
