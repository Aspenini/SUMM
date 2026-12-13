//! Download queue.

use summ_engine::summ_core::model::*;

use crate::Tone;
use crate::app::{App, ToastLevel, fmt_bytes};
use crate::ui::{Card, Ui};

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

impl App {
    pub fn view_downloads(&mut self) -> Ui {
        let mut ui = Ui::new("downloads", "Downloads");
        ui.subtitle(format!(
            "Up to {} at once. Files are checked against GameBanana's MD5 or the pinned SHA-256 before use; nothing downloaded is ever run.",
            self.settings.max_concurrent_downloads
        ));
        let finished = self.downloads.iter().filter(|d| d.state.is_terminal() && d.state != DownloadState::Completed).count();
        let clear = ui
            .btn("Clear failed", |a| {
                let ids: Vec<String> = a.downloads.iter().filter(|d| d.state.is_terminal() && d.state != DownloadState::Completed).map(|d| d.id.clone()).collect();
                a.run(
                    "dl-clear",
                    move |e| {
                        for id in &ids {
                            e.remove_download(id, true)?;
                        }
                        Ok(())
                    },
                    |a, _| {
                        a.downloads = a.engine.downloads();
                        a.toast(ToastLevel::Info, "Removed failed and cancelled downloads");
                    },
                );
            })
            .enabled(finished > 0);
        ui.header_action(clear);

        if self.downloads.is_empty() {
            ui.muted("No downloads yet.");
        }
        for d in self.downloads.clone() {
            let progress = match d.bytes_total {
                Some(total) => format!("{} of {}", fmt_bytes(d.bytes_done), fmt_bytes(total)),
                None => fmt_bytes(d.bytes_done),
            };
            let speed = (d.state == DownloadState::Running && d.speed_bps > 0)
                .then(|| format!(" · {}/s{}", fmt_bytes(d.speed_bps), d.eta_seconds.map(|e| format!(" · {}m {}s left", e / 60, e % 60)).unwrap_or_default()));
            let installed = d.gb_file_id.is_some() && self.mods.iter().any(|m| m.gb_file_id == d.gb_file_id);
            let tone = match d.state {
                DownloadState::Failed => Tone::Danger,
                DownloadState::Completed => Tone::Success,
                _ => Tone::Muted,
            };
            let mut card = Card::new(d.label.clone()).muted(format!("{} · {}{}", d.file_name, progress, speed.unwrap_or_default())).badge(state_label(d.state), tone);
            let id = d.id.clone();
            match d.state {
                DownloadState::Running | DownloadState::Queued => {
                    let b = ui.btn("Pause", move |a| {
                        let id = id.clone();
                        a.run("dl-op", move |e| e.pause_download(&id), |_, _| {});
                    });
                    card = card.action(b);
                }
                DownloadState::Paused | DownloadState::Failed | DownloadState::Cancelled => {
                    let b = ui.btn(if d.state == DownloadState::Paused { "Resume" } else { "Retry" }, move |a| {
                        let id = id.clone();
                        a.run("dl-op", move |e| e.resume_download(&id), |_, _| {});
                    });
                    card = card.action(b);
                }
                // Framework release assets (no GameBanana source) are installed from Frameworks.
                DownloadState::Completed if d.gb_mod_id.is_some() => {
                    let b = ui.btn(if installed { "Install again" } else { "Install" }, move |a| a.plan_download(id.clone())).primary().enabled(self.setup.emulator.is_some());
                    card = card.action(b);
                    if let Some(p) = d.local_path.clone() {
                        let b = ui.btn("Show file", move |_| {
                            let dir = std::path::Path::new(&p).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or(p.clone());
                            let _ = summ_engine::open_external(&dir);
                        });
                        card = card.action(b);
                    }
                }
                DownloadState::Verifying | DownloadState::Completed => {}
            }
            let id = d.id.clone();
            if !d.state.is_terminal() {
                let b = ui.btn("Cancel", move |a| {
                    let id = id.clone();
                    a.run("dl-op", move |e| e.cancel_download(&id), |_, _| {});
                });
                card = card.action(b);
            } else {
                let b = ui.btn("Remove", move |a| {
                    let id = id.clone();
                    let gone = id.clone();
                    a.run("dl-op", move |e| e.remove_download(&id, true), move |a, _| a.downloads.retain(|d| d.id != gone));
                });
                card = card.action(b);
            }
            if matches!(d.state, DownloadState::Running | DownloadState::Paused | DownloadState::Verifying) {
                let pct = d.bytes_total.filter(|t| *t > 0).map(|t| d.bytes_done as f32 / t as f32).unwrap_or(0.0);
                card = card.progress(pct);
            }
            if let Some(e) = &d.error {
                card = card.tone(e.clone(), Tone::Danger);
            }
            if d.attempts > 1 && !d.state.is_terminal() {
                card = card.muted(format!("Attempt {}", d.attempts));
            }
            ui.card(card);
        }
        ui
    }
}
