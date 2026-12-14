//! Settings.

use summ_engine::summ_core::model::*;

use crate::app::{App, ToastLevel, WizardState};
use crate::ui::{Bt, Card, Ui};

impl App {
    pub fn save_settings(&mut self, s: AppSettings) {
        let theme_changed = s.theme != self.settings.theme;
        match self.engine.set_settings(s.clone()) {
            Ok(()) => {
                self.settings = s;
                if theme_changed {
                    self.apply_theme();
                }
            }
            Err(e) => self.toast(ToastLevel::Error, crate::app::friendly(&e)),
        }
    }

    fn stepper(ui: &mut Ui, value: u32, min: u32, max: u32, apply: fn(&mut AppSettings, u32)) -> Vec<Bt> {
        let dec = ui
            .btn("−", move |a| {
                let mut s = a.settings.clone();
                apply(&mut s, value.saturating_sub(1).max(min));
                a.save_settings(s);
            })
            .enabled(value > min);
        let inc = ui
            .btn("+", move |a| {
                let mut s = a.settings.clone();
                apply(&mut s, (value + 1).min(max));
                a.save_settings(s);
            })
            .enabled(value < max);
        vec![dec, Bt::label(value.to_string()), inc]
    }

    fn switch_row(ui: &mut Ui, title: &str, detail: &str, value: bool, apply: fn(&mut AppSettings, bool)) {
        let id = ui.on_bool(move |a, v| {
            let mut s = a.settings.clone();
            apply(&mut s, v);
            a.save_settings(s);
        });
        ui.card(Card::new(title).muted(detail).switch(value, id));
    }

    pub fn view_settings(&mut self) -> Ui {
        let s = self.settings.clone();
        let mut ui = Ui::new("settings", "Settings");

        ui.heading("Appearance and content");
        let mut themes = Card::new("Theme");
        // "System" (the shared default) is shown as Dark.
        let current = if s.theme == ThemeMode::System { ThemeMode::Dark } else { s.theme };
        for (mode, label) in [(ThemeMode::Dark, "Dark"), (ThemeMode::Oled, "OLED black"), (ThemeMode::Light, "Light")] {
            let b = ui
                .btn(label, move |a| {
                    let mut s = a.settings.clone();
                    s.theme = mode;
                    a.save_settings(s);
                })
                .selected(current == mode);
            themes = themes.button(b);
        }
        ui.card(themes);
        let mut mature = Card::new("Mature content").muted("Follows GameBanana's content warnings.");
        for (mode, label) in [(MatureFilter::Hide, "Hide"), (MatureFilter::Blur, "Hide previews"), (MatureFilter::Show, "Show")] {
            let b = ui
                .btn(label, move |a| {
                    let mut s = a.settings.clone();
                    s.mature_filter = mode;
                    a.save_settings(s);
                    a.discover.results = None;
                    a.load_discover();
                })
                .selected(s.mature_filter == mode);
            mature = mature.button(b);
        }
        ui.card(mature);
        ui.card(
            Card::new("Keyboard and controller")
                .muted("Keyboard: Ctrl+1…4 open the main pages and Ctrl+5 Settings, Ctrl+F searches, F5 refreshes, Esc goes back, Tab moves between controls.")
                .muted("Controller: D-pad or left stick moves, A selects, B goes back, LT/RT switch pages, the right stick scrolls."),
        );

        ui.heading("Downloads and updates");
        let mut conc = Card::new("Parallel downloads").muted("How many files download at the same time.");
        for b in Self::stepper(&mut ui, s.max_concurrent_downloads, 1, 8, |s, v| s.max_concurrent_downloads = v) {
            conc = conc.action(b);
        }
        ui.card(conc);
        let mut keep = Card::new("Keep finished downloads (days)").muted("Completed archives are removed after this many days.");
        for b in Self::stepper(&mut ui, s.keep_completed_downloads_days, 1, 90, |s, v| s.keep_completed_downloads_days = v) {
            keep = keep.action(b);
        }
        ui.card(keep);
        Self::switch_row(&mut ui, "Check for mod updates", "Compare installed GameBanana mods with their latest files.", s.check_mod_updates, |s, v| s.check_mod_updates = v);

        ui.heading("Storage");
        let paths = self.engine.paths().clone();
        ui.muted(format!("Data: {}", paths.data_dir.display()));
        ui.muted(format!("Downloads: {}", paths.downloads_dir.display()));
        ui.muted(format!("Cache: {}", paths.cache_dir.display()));
        let data = paths.data_dir.clone();
        let open = ui.btn("Open data folder", move |_| {
            let _ = summ_engine::open_external(&data.to_string_lossy());
        });
        let cleanup = ui.btn("Clean up cache and old downloads", |a| a.run("cleanup", |e| e.cleanup(), |a, msg| a.toast(ToastLevel::Success, msg)));
        let reset = ui.btn("Run setup again", |a| {
            a.run("reset", |e| e.reset_setup(), |a, _| a.wizard = Some(WizardState { step: 0, mode: SetupMode::Automatic }));
        });
        ui.buttons(vec![open, cleanup, reset]);

        ui.divider();
        ui.muted(format!(
            "SUMM {} — not affiliated with Nintendo, GameBanana or any emulator project. The interface is built with Slint (slint.dev), used under its Royalty-free License.",
            env!("CARGO_PKG_VERSION")
        ));
        ui
    }

    /// Framework options and the compatibility manifest, shown on the Frameworks tab.
    pub fn framework_options(&mut self, ui: &mut Ui) {
        let s = self.settings.clone();
        ui.heading("Options");
        Self::switch_row(
            ui,
            "Offer experimental frameworks",
            "Show framework versions whose compatibility is not confirmed. Automatic setup may then choose them when nothing better is known.",
            s.allow_experimental,
            |s, v| s.allow_experimental = v,
        );
        Self::switch_row(
            ui,
            "Skip loaders bundled in mods",
            "Leave out Skyline/Ozone/ARCropolis copies included in mod archives; manage them on this page instead.",
            s.skip_bundled_loaders,
            |s, v| s.skip_bundled_loaders = v,
        );

        ui.heading("Compatibility manifest");
        ui.muted(format!("Revision {} · {}", self.engine.manifest_revision(), self.engine.manifest_source()));
        ui.muted("Optional: an HTTPS folder that serves newer frameworks.json, compatibility.json and emulators.json. Older revisions are refused.");
        let save = ui.btn("Save", |a| {
            let url = a.input("manifest-url").trim().to_string();
            let mut s = a.settings.clone();
            s.remote_manifest_url = (!url.is_empty()).then_some(url);
            a.save_settings(s);
            a.toast(ToastLevel::Success, "Saved");
        });
        let refresh = ui.btn("Update now", |a| {
            a.run(
                "manifests",
                |e| e.refresh_manifests(),
                |a, rev| {
                    a.toast(ToastLevel::Success, format!("Compatibility manifest at revision {rev}"));
                    a.resolved = None;
                    a.load_frameworks();
                },
            );
        });
        ui.input("manifest-url", "", "https://… (folder containing frameworks.json, compatibility.json, emulators.json)", &self.input("manifest-url"), vec![save, refresh]);

    }
}
