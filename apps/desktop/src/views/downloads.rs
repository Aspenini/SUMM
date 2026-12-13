//! Download queue.

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::progress::Progress;
use gpui_component::{ActiveTheme, Disableable, Sizable, h_flex, v_flex};
use summ_engine::summ_core::model::*;

use crate::app::{SummApp, ToastLevel, card, fmt_bytes, header, muted, small_button};

fn state_label(s: DownloadState) -> &'static str {
    match s {
        DownloadState::Queued => "Queued",
        DownloadState::Running => "Downloading",
        DownloadState::Paused => "Paused",
        DownloadState::Verifying => "Verifying",
        DownloadState::Completed => "Completed",
        DownloadState::Failed => "Failed",
        DownloadState::Cancelled => "Cancelled",
    }
}

impl SummApp {
    pub fn render_downloads(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let mut list = v_flex().gap_2();
        for (i, d) in self.downloads.clone().into_iter().enumerate() {
            let pct = d.bytes_total.filter(|t| *t > 0).map(|t| (d.bytes_done as f32 / t as f32 * 100.0).min(100.0)).unwrap_or(0.0);
            let progress = match d.bytes_total {
                Some(total) => format!("{} of {}", fmt_bytes(d.bytes_done), fmt_bytes(total)),
                None => fmt_bytes(d.bytes_done),
            };
            let speed = (d.state == DownloadState::Running && d.speed_bps > 0).then(|| {
                format!(
                    " · {}/s{}",
                    fmt_bytes(d.speed_bps),
                    d.eta_seconds.map(|e| format!(" · {}m {}s left", e / 60, e % 60)).unwrap_or_default()
                )
            });
            let installed = d.gb_file_id.is_some() && self.mods.iter().any(|m| m.gb_file_id == d.gb_file_id);
            let (id1, id2, id3, id4, id5) = (d.id.clone(), d.id.clone(), d.id.clone(), d.id.clone(), d.id.clone());
            let state_color = match d.state {
                DownloadState::Failed => t.danger,
                DownloadState::Completed => t.success,
                _ => t.muted_foreground,
            };
            let mut actions = h_flex().gap_1();
            match d.state {
                DownloadState::Running | DownloadState::Queued => {
                    actions = actions.child(small_button(SharedString::from(format!("pause-{i}")), "Pause").on_click(cx.listener(move |this, _, _, cx| {
                        let id = id1.clone();
                        this.run("dl-op", cx, move |e| e.pause_download(&id), |_, _, _| {});
                    })));
                }
                DownloadState::Paused | DownloadState::Failed | DownloadState::Cancelled => {
                    actions = actions.child(small_button(SharedString::from(format!("resume-{i}")), if d.state == DownloadState::Paused { "Resume" } else { "Retry" }).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let id = id1.clone();
                            this.run("dl-op", cx, move |e| e.resume_download(&id), |_, _, _| {});
                        },
                    )));
                }
                // Framework release assets (no GameBanana source) are installed from Frameworks.
                DownloadState::Completed if d.gb_mod_id.is_some() => {
                    actions = actions.child(
                        Button::new(("install-dl", i))
                            .small()
                            .primary()
                            .label(if installed { "Install again" } else { "Install" })
                            .disabled(self.setup.emulator.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| this.plan_download(id2.clone(), cx))),
                    );
                    if let Some(p) = d.local_path.clone() {
                        actions = actions.child(small_button(SharedString::from(format!("reveal-{i}")), "Show file").on_click(move |_, _, _| {
                            let dir = std::path::Path::new(&p).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or(p.clone());
                            let _ = summ_engine::open_external(&dir);
                        }));
                    }
                }
                DownloadState::Verifying | DownloadState::Completed => {}
            }
            if !d.state.is_terminal() {
                actions = actions.child(small_button(SharedString::from(format!("cancel-{i}")), "Cancel").on_click(cx.listener(move |this, _, _, cx| {
                    let id = id3.clone();
                    this.run("dl-op", cx, move |e| e.cancel_download(&id), |_, _, _| {});
                })));
            } else {
                actions = actions.child(small_button(SharedString::from(format!("remove-{i}")), "Remove").on_click(cx.listener(move |this, _, _, cx| {
                    let id = id4.clone();
                    let id_ui = id5.clone();
                    this.run("dl-op", cx, move |e| e.remove_download(&id, true), move |this, _, _| this.downloads.retain(|d| d.id != id_ui));
                })));
            }
            list = list.child(
                card(cx)
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().font_weight(FontWeight::MEDIUM).child(d.label.clone()))
                                    .child(muted(format!("{} · {}{}", d.file_name, progress, speed.unwrap_or_default()), cx)),
                            )
                            .child(div().text_sm().text_color(state_color).child(state_label(d.state)))
                            .child(actions),
                    )
                    .when(matches!(d.state, DownloadState::Running | DownloadState::Paused | DownloadState::Verifying), |c| c.child(Progress::new().value(pct)))
                    .when_some(d.error.clone(), |c, e| c.child(div().text_sm().text_color(t.danger).child(e)))
                    .when(d.attempts > 1 && !d.state.is_terminal(), |c| c.child(muted(format!("Attempt {}", d.attempts), cx))),
            );
        }
        let finished = self.downloads.iter().filter(|d| d.state.is_terminal()).count();
        v_flex()
            .size_full()
            .child(header(
                "Downloads",
                Some(format!(
                    "Up to {} at once. Files are checked against GameBanana's MD5 or the pinned SHA-256 before use; nothing downloaded is ever run.",
                    self.settings.max_concurrent_downloads
                )),
                vec![small_button("clear-finished", "Clear finished")
                    .disabled(finished == 0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let ids: Vec<String> = this.downloads.iter().filter(|d| d.state.is_terminal() && d.state != DownloadState::Completed).map(|d| d.id.clone()).collect();
                        this.run(
                            "dl-clear",
                            cx,
                            move |e| {
                                for id in &ids {
                                    e.remove_download(id, true)?;
                                }
                                Ok(())
                            },
                            |this, _, _| {
                                this.downloads = this.engine.downloads();
                                this.toast(ToastLevel::Info, "Removed failed and cancelled downloads");
                            },
                        );
                    }))
                    .into_any_element()],
                cx,
            ))
            .child(
                v_flex()
                    .id("downloads-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_6()
                    .py_4()
                    .gap_2()
                    .when(self.downloads.is_empty(), |d| d.child(muted("No downloads yet.", cx)))
                    .child(list),
            ).into_any_element()
    }
}
