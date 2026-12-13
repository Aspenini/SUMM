//! Framework manager: status, compatibility-resolved versions and installation.

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use summ_engine::summ_core::model::*;

use crate::app::{SummApp, ToastLevel, card, fmt_bytes, header, muted, small_button, status_color};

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

impl SummApp {
    pub fn install_resolved(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.resolved.clone() else { return };
        let replace = self.replace_manual;
        self.run(
            "fw-install",
            cx,
            move |e| e.install_frameworks(r.selections, replace),
            |this, w, cx| {
                this.toast(ToastLevel::Success, "Frameworks installed");
                this.toast_all(ToastLevel::Info, w);
                this.load_frameworks(cx);
            },
        );
    }

    /// The candidate list with version choice (advanced mode). Shared with the setup wizard.
    pub fn render_candidates(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let Some(r) = self.resolved.clone() else {
            return v_flex().child(muted(if self.is_busy("resolve") { "Checking compatibility…" } else { "Compatibility not checked yet." }, cx)).into_any_element();
        };
        let advanced = self.fw_mode == SetupMode::Advanced;
        let mut col = v_flex().gap_2();
        col = col.child(muted(
            format!(
                "Smash {} · {} {} · {:?} · manifest revision {}",
                r.game_version,
                r.emulator_backend,
                r.emulator_version.clone().unwrap_or_else(|| "(version unknown)".into()),
                r.os,
                r.manifest_revision
            ),
            cx,
        ));
        for b in &r.blocking_issues {
            col = col.child(div().text_sm().text_color(t.danger).child(b.clone()));
        }
        for w in &r.warnings {
            col = col.child(div().text_sm().text_color(t.warning).child(w.clone()));
        }
        for (i, c) in r.selections.iter().enumerate() {
            let alts: Vec<FrameworkCandidate> = r.alternatives.iter().filter(|a| a.framework_id == c.framework_id).cloned().collect();
            let mut versions = h_flex().gap_1().flex_wrap();
            if advanced {
                let mut all = vec![c.clone()];
                all.extend(alts.into_iter().filter(|a| a.version != c.version));
                for (j, a) in all.into_iter().enumerate() {
                    let fid = a.framework_id.clone();
                    let ver = a.version.clone();
                    let selected = a.version == c.version;
                    versions = versions.child(
                        Button::new(SharedString::from(format!("ver-{i}-{j}")))
                            .xsmall()
                            .when(!selected, |b| b.ghost())
                            .selected(selected)
                            .label(format!("{} ({})", a.version, support_label(a.status)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.fw_choice.insert(fid.clone(), ver.clone());
                                this.load_resolved(cx);
                            })),
                    );
                }
            }
            let fid = c.framework_id.clone();
            col = col.child(
                card(cx)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(format!("{} {}", c.name, c.version)))
                            .child(div().text_sm().text_color(status_color(c.status, cx)).child(support_label(c.status)))
                            .when(advanced && !c.recommended, |h| {
                                h.child(small_button(SharedString::from(format!("drop-{i}")), "Remove").on_click(cx.listener(move |this, _, _, cx| {
                                    this.fw_extra.retain(|x| x != &fid);
                                    this.fw_choice.remove(&fid);
                                    this.load_resolved(cx);
                                })))
                            }),
                    )
                    .child(muted(format!("{} · {}", c.asset_name, fmt_bytes(c.size)), cx))
                    .children(c.notes.iter().map(|n| muted(n.clone(), cx)))
                    .when(c.sha256.is_none(), |d| d.child(div().text_sm().text_color(t.danger).child("No pinned checksum — SUMM will not install this release.")))
                    .child(h_flex().gap_2().children(c.evidence.iter().enumerate().map(|(k, url)| {
                        let u = url.clone();
                        div()
                            .id(SharedString::from(format!("ev-{i}-{k}")))
                            .text_xs()
                            .text_color(t.link)
                            .cursor_pointer()
                            .child(if k == 0 { "Evidence".to_string() } else { format!("Evidence {}", k + 1) })
                            .on_click(move |_, _, cx| cx.open_url(&u))
                    })))
                    .when(advanced, |d| d.child(versions)),
            );
        }
        if advanced {
            // Optional frameworks not selected yet.
            let mut optional: Vec<FrameworkCandidate> = r.alternatives.iter().filter(|a| !r.selections.iter().any(|s| s.framework_id == a.framework_id)).cloned().collect();
            optional.dedup_by(|a, b| a.framework_id == b.framework_id);
            for (i, o) in optional.into_iter().enumerate() {
                let fid = o.framework_id.clone();
                col = col.child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().text_sm().child(format!("Add {} ({})", o.name, support_label(o.status))))
                        .child(small_button(SharedString::from(format!("add-fw-{i}")), "Add").on_click(cx.listener(move |this, _, _, cx| {
                            if !this.fw_extra.contains(&fid) {
                                this.fw_extra.push(fid.clone());
                            }
                            this.load_resolved(cx);
                        }))),
                );
            }
        }
        let manual = self.frameworks.iter().any(|f| f.state == InstalledState::Unmanaged);
        let can_install = r.blocking_issues.is_empty() && !r.selections.is_empty() && self.setup.storage_ok && (!manual || self.replace_manual);
        col.when(manual, |c| {
            c.child(
                Checkbox::new("replace-manual")
                    .checked(self.replace_manual)
                    .label("Replace manually installed framework files (they are moved to .summ/replaced, not deleted)")
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.replace_manual = *v;
                        cx.notify();
                    })),
            )
        })
        .child(
            Button::new("fw-install")
                .primary()
                .label("Install selected frameworks")
                .loading(self.is_busy("fw-install"))
                .disabled(!can_install || self.is_busy("fw-install"))
                .on_click(cx.listener(|this, _, _, cx| this.install_resolved(cx))),
        ).into_any_element()
    }

    pub fn render_frameworks(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.setup.emulator.is_none() {
            return v_flex().size_full().child(header("Frameworks", None, vec![], cx)).child(div().p_6().child(muted("Choose an emulator in Emulator Setup first.", cx))).into_any_element();
        }
        let t = cx.theme().clone();
        let mut status = v_flex().gap_2();
        for (i, f) in self.frameworks.clone().into_iter().enumerate() {
            let color = match f.state {
                InstalledState::Managed => t.success,
                InstalledState::NotInstalled => t.muted_foreground,
                InstalledState::Unmanaged => t.info,
                _ => t.warning,
            };
            let (id1, id2) = (f.framework_id.clone(), f.framework_id.clone());
            status = status.child(
                card(cx)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(format!("{}{}", f.name, f.installed_version.as_ref().map(|v| format!(" {v}")).unwrap_or_default())))
                            .child(div().text_sm().text_color(color).child(state_label(f.state)))
                            .when(matches!(f.state, InstalledState::Partial | InstalledState::Modified), |h| {
                                h.child(small_button(SharedString::from(format!("repair-{i}")), "Repair").on_click(cx.listener(move |this, _, _, cx| {
                                    let id = id1.clone();
                                    this.run("fw-repair", cx, move |e| e.repair_framework(&id), |this, w, _| {
                                        this.toast(ToastLevel::Success, "Repaired");
                                        this.toast_all(ToastLevel::Info, w);
                                    });
                                })))
                            })
                            .when(matches!(f.state, InstalledState::Managed | InstalledState::Partial | InstalledState::Modified), |h| {
                                h.child(Button::new(("fw-uninstall", i)).small().danger().ghost().label("Uninstall").on_click(cx.listener(move |this, _, _, cx| {
                                    let id = id2.clone();
                                    this.run("fw-uninstall", cx, move |e| e.uninstall_framework(&id), |this, w, _| {
                                        this.toast(ToastLevel::Success, "Uninstalled");
                                        this.toast_all(ToastLevel::Info, w);
                                    });
                                })))
                            }),
                    )
                    .children(f.notes.iter().map(|n| muted(n.clone(), cx)))
                    .when(!f.missing_files.is_empty(), |c| c.child(div().text_sm().text_color(t.warning).child(format!("Missing: {}", f.missing_files.join(", "))))),
            );
        }
        let mode = self.fw_mode;
        v_flex()
            .size_full()
            .child(header(
                "Frameworks",
                Some("Versions come from SUMM's compatibility manifest. Newer releases are not assumed to work.".into()),
                vec![
                    Button::new("mode-auto").small().when(mode != SetupMode::Automatic, |b| b.ghost()).selected(mode == SetupMode::Automatic).label("Automatic").on_click(cx.listener(|this, _, _, cx| {
                        this.fw_mode = SetupMode::Automatic;
                        this.fw_choice.clear();
                        this.fw_extra.clear();
                        this.load_resolved(cx);
                    }))
                    .into_any_element(),
                    Button::new("mode-adv").small().when(mode != SetupMode::Advanced, |b| b.ghost()).selected(mode == SetupMode::Advanced).label("Advanced").on_click(cx.listener(|this, _, _, cx| {
                        this.fw_mode = SetupMode::Advanced;
                        this.load_resolved(cx);
                    }))
                    .into_any_element(),
                ],
                cx,
            ))
            .child(
                v_flex()
                    .id("fw-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_6()
                    .py_4()
                    .gap_4()
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("On this SD card"))
                    .child(status)
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Recommended for your setup"))
                    .child(self.render_candidates(cx)),
            )
            .into_any_element()
    }
}
