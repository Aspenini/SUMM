//! Profiles: saved sets of enabled mods, optionally tied to an ARCropolis workspace.

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;
use gpui_component::{ActiveTheme, Disableable, Sizable, h_flex, v_flex};

use crate::app::{SummApp, ToastLevel, card, fmt_date, header, muted, small_button};

impl SummApp {
    pub fn render_profiles(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.setup.emulator.is_none() {
            return v_flex().size_full().child(header("Profiles", None, vec![], cx)).child(div().p_6().child(muted("Choose an emulator in Emulator Setup first.", cx))).into_any_element();
        }
        let t = cx.theme().clone();
        let mut list = v_flex().gap_2();
        for (i, p) in self.profiles.clone().into_iter().enumerate() {
            let names: Vec<String> = p.mod_ids.iter().map(|id| self.mods.iter().find(|m| &m.id == id).map(|m| m.name.clone()).unwrap_or_else(|| "(missing mod)".into())).collect();
            let (id1, id2, id3, id4) = (p.id.clone(), p.id.clone(), p.id.clone(), p.id.clone());
            let pview = p.clone();
            list = list.child(
                card(cx)
                    .when(p.active, |c| c.border_color(t.primary))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .child(div().font_weight(FontWeight::MEDIUM).child(format!("{}{}", p.name, if p.active { " (active)" } else { "" })))
                                    .child(muted(
                                        format!(
                                            "{} mod(s){} · updated {}",
                                            p.mod_ids.len(),
                                            p.arc_workspace.as_ref().map(|w| format!(" · ARCropolis workspace \"{w}\"")).unwrap_or_default(),
                                            fmt_date(p.updated_at)
                                        ),
                                        cx,
                                    ))
                                    .when_some(p.description.clone(), |d, s| d.child(muted(s, cx))),
                            )
                            .child(Button::new(("apply-profile", i)).small().primary().label("Apply").disabled(self.is_busy("apply")).on_click(cx.listener(move |this, _, _, cx| {
                                let id = id1.clone();
                                this.run("apply", cx, move |e| e.apply_profile(&id), |this, r, cx| {
                                    this.toast(ToastLevel::Success, format!("Profile applied: {} enabled, {} disabled", r.enabled.len(), r.disabled.len()));
                                    if let Some(w) = r.workspace_updated {
                                        this.toast(ToastLevel::Info, format!("ARCropolis workspace \"{w}\" is now active"));
                                    }
                                    this.toast_all(ToastLevel::Info, r.warnings);
                                    this.load_profiles(cx);
                                    this.load_mods(cx);
                                });
                            })))
                            .child(small_button(SharedString::from(format!("save-profile-{i}")), "Save current").on_click(cx.listener(move |this, _, _, cx| {
                                let mut v = pview.clone();
                                v.mod_ids = this.mods.iter().filter(|m| m.enabled).map(|m| m.id.clone()).collect();
                                this.run("profile-save", cx, move |e| e.update_profile(v), |this, _, cx| {
                                    this.toast(ToastLevel::Success, "Profile updated from the currently enabled mods");
                                    this.load_profiles(cx);
                                });
                            })))
                            .child(small_button(SharedString::from(format!("export-profile-{i}")), "Copy export").on_click(cx.listener(move |this, _, _, cx| {
                                let id = id2.clone();
                                this.run("export", cx, move |e| e.export_profile(&id), |this, json, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(json));
                                    this.toast(ToastLevel::Success, "Profile copied to the clipboard");
                                });
                            })))
                            .child(small_button(SharedString::from(format!("export-file-{i}")), "Export file…").on_click(cx.listener(move |this, _, _, cx| {
                                let id = id3.clone();
                                let dir = dirs_home();
                                let rx = cx.prompt_for_new_path(&dir, Some("profile.summ.json"));
                                let engine = this.engine.clone();
                                cx.spawn(async move |this, cx| {
                                    if let Ok(Ok(Some(path))) = rx.await {
                                        let r = engine.export_profile(&id).and_then(|j| std::fs::write(&path, j).map_err(Into::into));
                                        let _ = this.update(cx, |this, cx| {
                                            match r {
                                                Ok(_) => this.toast(ToastLevel::Success, format!("Saved {}", path.display())),
                                                Err(e) => this.toast(ToastLevel::Error, e.to_string()),
                                            }
                                            cx.notify();
                                        });
                                    }
                                })
                                .detach();
                            })))
                            .child(Button::new(("delete-profile", i)).small().danger().ghost().label("Delete").on_click(cx.listener(move |this, _, _, cx| {
                                let id = id4.clone();
                                this.run("profile-delete", cx, move |e| e.delete_profile(&id), |this, _, cx| this.load_profiles(cx));
                            }))),
                    )
                    .when(!names.is_empty(), |c| c.child(muted(names.join(", "), cx))),
            );
        }

        let missing = self.last_import.clone().map(|r| r.missing).unwrap_or_default();
        let mut missing_list = v_flex().gap_1();
        for (i, m) in missing.iter().enumerate() {
            let gb = m.gb_mod_id;
            missing_list = missing_list.child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().text_sm().child(m.name.clone()))
                    .when_some(gb, |h, gb| {
                        h.child(small_button(SharedString::from(format!("missing-{i}")), "Find on GameBanana").on_click(cx.listener(move |this, _, _, cx| {
                            this.go(crate::app::Section::Discover, cx);
                            this.open_mod(gb, cx);
                        })))
                    })
                    .when(gb.is_none(), |h| h.child(muted("not from GameBanana — install it manually", cx))),
            );
        }

        v_flex()
            .size_full()
            .child(header("Profiles", Some("Switch between sets of enabled mods. Applying a profile only enables and disables mods; nothing is deleted.".into()), vec![], cx))
            .child(
                v_flex()
                    .id("profiles-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_6()
                    .py_4()
                    .gap_4()
                    .child(
                        card(cx)
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("New profile from the currently enabled mods"))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(div().w(px(260.)).child(Input::new(&self.profile_name)))
                                    .child(div().w(px(260.)).child(Input::new(&self.profile_ws)))
                                    .child(Button::new("create-profile").small().primary().label("Create").on_click(cx.listener(|this, _, _, cx| {
                                        let name = this.profile_name.read(cx).value().trim().to_string();
                                        let ws = this.profile_ws.read(cx).value().trim().to_string();
                                        if name.is_empty() {
                                            this.toast(ToastLevel::Error, "Enter a profile name");
                                            cx.notify();
                                            return;
                                        }
                                        let ws = (!ws.is_empty()).then_some(ws);
                                        this.run("profile-create", cx, move |e| e.create_profile(&name, None, ws), |this, p, cx| {
                                            this.toast(ToastLevel::Success, format!("Created {}", p.name));
                                            this.load_profiles(cx);
                                        });
                                    }))),
                            )
                            .child(muted("With a workspace name, applying the profile also writes and activates that ARCropolis workspace.", cx)),
                    )
                    .when(self.profiles.is_empty(), |d| d.child(muted("No profiles yet.", cx)))
                    .child(list)
                    .child(
                        card(cx)
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Import a profile"))
                            .child(div().h(px(120.)).child(Input::new(&self.import_input).h_full()))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(small_button("import-profile", "Import").on_click(cx.listener(|this, _, _, cx| {
                                        let json = this.import_input.read(cx).value().to_string();
                                        this.run("import", cx, move |e| e.import_profile(&json), |this, r, cx| {
                                            this.toast(ToastLevel::Success, format!("Imported {}", r.profile.name));
                                            if !r.missing.is_empty() {
                                                this.toast(ToastLevel::Info, format!("{} mod(s) from this profile are not installed", r.missing.len()));
                                            }
                                            this.last_import = Some(r);
                                            this.load_profiles(cx);
                                        });
                                    })))
                                    .child(small_button("import-profile-file", "Open file…").on_click(cx.listener(|this, _, _, cx| {
                                        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Import".into()) });
                                        this.after_pick(rx, cx, |this, p, cx| {
                                            this.run(
                                                "import",
                                                cx,
                                                move |e| {
                                                    let meta = std::fs::metadata(&p)?;
                                                    if meta.len() > 4 * 1024 * 1024 {
                                                        return Err(summ_engine::summ_core::SummError::InvalidInput("profile file is too large".into()));
                                                    }
                                                    let json = std::fs::read_to_string(&p)?;
                                                    e.import_profile(&json)
                                                },
                                                |this, r, cx| {
                                                    this.toast(ToastLevel::Success, format!("Imported {}", r.profile.name));
                                                    this.last_import = Some(r);
                                                    this.load_profiles(cx);
                                                },
                                            );
                                        });
                                    }))),
                            )
                            .when(!missing.is_empty(), |c| c.child(div().font_weight(FontWeight::MEDIUM).child("Not installed")).child(missing_list)),
                    ),
            )
            .into_any_element()
    }
}

fn dirs_home() -> std::path::PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(Into::into).unwrap_or_else(|| ".".into())
}
