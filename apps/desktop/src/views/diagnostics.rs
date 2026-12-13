//! Diagnostics report and sanitized export.

use summ_engine::summ_core::model::*;

use crate::Tone;
use crate::app::{App, ToastLevel, fmt_date};
use crate::ui::{Card, Ui};

impl App {
    pub fn view_diagnostics(&mut self) -> Ui {
        let report = self.diagnostics.clone();
        let mut ui = Ui::new("diagnostics", "Diagnostics");
        if let Some(r) = &report {
            ui.subtitle(format!("Generated {}", fmt_date(r.generated_at)));
        }
        let refresh = ui.btn("Refresh", |a| a.load_diagnostics());
        ui.header_action(refresh);
        let copy = ui.btn("Copy report", |a| {
            a.run(
                "diag-export",
                |e| Ok(e.export_diagnostics()),
                |a, text| {
                    if a.copy_text(text) {
                        a.toast(ToastLevel::Success, "Sanitized report copied to the clipboard");
                    }
                },
            );
        });
        ui.header_action(copy);
        let save = ui.btn("Save report…", |a| {
            let dir = a.engine.paths().logs_dir.clone();
            let _ = std::fs::create_dir_all(&dir);
            let Some(path) = rfd::FileDialog::new().set_title("Save diagnostics report").set_directory(&dir).set_file_name("summ-diagnostics.txt").save_file() else { return };
            a.run(
                "diag-save",
                move |e| {
                    std::fs::write(&path, e.export_diagnostics())?;
                    Ok(path)
                },
                |a, path| a.toast(ToastLevel::Success, format!("Saved {}", path.display())),
            );
        });
        ui.header_action(save);

        ui.muted("The exported report replaces your user name and home folder, and leaves out keys, credentials, e-mail addresses and URL query strings.");
        match &report {
            None => ui.muted("Collecting…"),
            Some(r) => {
                ui.text(r.runtime_note.clone(), Tone::Warning);
                let mut last_cat = String::new();
                for item in &r.items {
                    if item.category != last_cat {
                        last_cat = item.category.clone();
                        ui.heading(item.category.clone());
                    }
                    let (tone, mark) = match item.level {
                        DiagLevel::Ok => (Tone::Success, "OK"),
                        DiagLevel::Info => (Tone::Muted, "Info"),
                        DiagLevel::Warning => (Tone::Warning, "Warning"),
                        DiagLevel::Error => (Tone::Danger, "Error"),
                    };
                    ui.card(Card::new(item.title.clone()).badge(mark, tone).muted(item.detail.clone()));
                }
            }
        }
        ui
    }
}
