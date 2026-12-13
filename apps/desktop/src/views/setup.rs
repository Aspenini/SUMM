//! Emulator setup and the first-run wizard.

use summ_engine::summ_core::model::*;

use crate::Tone;
use crate::app::{App, Section, ToastLevel, WizardState};
use crate::ui::{Card, Ui};

const WIZARD_STEPS: [&str; 4] = ["Welcome", "Emulator", "Game version", "Frameworks"];

fn location(e: &EmulatorInstall) -> String {
    match &e.sdmc {
        StorageLocation::LocalPath { path } => path.clone(),
        StorageLocation::AndroidTree { tree_uri, sdmc_subpath } => format!("{tree_uri} / {sdmc_subpath}"),
        StorageLocation::Unset => "SD card location unknown".into(),
    }
}

impl App {
    pub fn use_emulator(&mut self, install: EmulatorInstall) {
        self.run(
            "set-emulator",
            move |e| {
                let s = e.set_active_emulator(install)?;
                let g = e.game_version().ok();
                Ok((s, g))
            },
            |a, (s, g)| {
                let ok = s.storage_ok;
                let msg = s.storage_message.clone();
                a.setup = s;
                a.game_detection = g;
                a.saved_emulators = a.engine.saved_emulators();
                if ok {
                    a.toast(ToastLevel::Success, "Emulator selected");
                } else {
                    a.toast(ToastLevel::Error, msg.unwrap_or_else(|| "The SD card folder is not writable".into()));
                }
                a.mods.clear();
                a.frameworks.clear();
                a.resolved = None;
                a.refresh_setup();
            },
        );
    }

    fn scan_emulators(&mut self) {
        self.run(
            "scan",
            |e| Ok(e.discover_emulators()),
            |a, d| {
                if d.is_empty() {
                    a.toast(ToastLevel::Info, "No emulator found automatically. Choose its folder or executable below.");
                }
                a.discovered = d;
            },
        );
    }

    pub fn use_path(&mut self, path: String) {
        let path = path.trim().to_string();
        if path.is_empty() {
            self.toast(ToastLevel::Info, "Enter or choose a folder first");
            return;
        }
        self.run("from-path", move |e| e.emulator_from_path("eden", &path), |a, inst| a.use_emulator(inst));
    }

    fn emulator_picker(&mut self, ui: &mut Ui) {
        let scan = ui.btn(if self.is_busy("scan") { "Detecting…" } else { "Detect emulators" }, |a| a.scan_emulators()).enabled(!self.is_busy("scan"));
        let use_path = ui.btn("Use path", |a| {
            let p = a.input("path");
            a.use_path(p);
        });
        let browse = ui.btn("Browse…", |a| {
            if let Some(p) = crate::views::mods::pick_path(true, "Choose Eden's data folder or a portable install") {
                a.inputs.insert("path".into(), p.clone());
                a.use_path(p);
            }
        });
        ui.buttons(vec![scan]);
        ui.input("path", "", "Folder or emulator executable path (Enter)", &self.input("path"), vec![use_path, browse]);
        ui.muted("Select Eden's data folder (the one containing sdmc, nand and keys), a portable install's folder, or its executable. SUMM only writes inside the virtual SD card.");

        let current = self.setup.emulator.clone();
        let mut all = self.discovered.clone();
        for s in &self.saved_emulators {
            if !all.iter().any(|d| d.id == s.id) {
                all.push(s.clone());
            }
        }
        for e in all {
            let active = current.as_ref().map(|c| &c.id) == Some(&e.id);
            let inst = e.clone();
            let b = ui.btn(if active { "In use" } else { "Use this" }, move |a| a.use_emulator(inst.clone())).primary().enabled(!active && !self.is_busy("set-emulator"));
            ui.card(
                Card::new(format!(
                    "{} {}{}{}",
                    e.display_name,
                    e.version.clone().unwrap_or_else(|| "(version unknown)".into()),
                    e.variant.as_ref().map(|v| format!(" · {v}")).unwrap_or_default(),
                    if e.portable { " · portable" } else { "" }
                ))
                .muted(format!("SD card: {}", location(&e)))
                .muted(e.executable.clone().map(|x| format!("Executable: {x}")).unwrap_or_default())
                .muted(format!("Found via {}", e.detection_source))
                .border_if(active, Tone::Accent)
                .action(b),
            );
        }
    }

    fn game_version_picker(&mut self, ui: &mut Ui) {
        let det = self.game_detection.clone();
        match &det {
            Some(d) if d.version.is_some() && d.source == "user" => ui.text(format!("Smash Ultimate {} (chosen manually)", d.version.clone().unwrap_or_default()), Tone::Normal),
            Some(d) if d.version.is_some() => ui.text(format!("Detected Smash Ultimate {} ({})", d.version.clone().unwrap_or_default(), d.source), Tone::Normal),
            Some(d) => ui.text(format!("Game version not detected: {}", d.detail), Tone::Warning),
            None => ui.text("Game version not detected.", Tone::Warning),
        }
        // When detection failed, the detail is already part of the message above.
        if let Some(s) = det.as_ref().filter(|d| d.version.is_some()).map(|d| d.detail.clone()).filter(|s| !s.is_empty()) {
            ui.muted(s);
        }
        ui.muted("If detection is wrong, pick the installed version (Eden shows it in the game list's Version column). Use \"Detect\" to go back to automatic detection.");
        let versions = self.engine.known_game_versions();
        let current = self.setup.game_version.clone();
        let selected = current.as_ref().and_then(|c| versions.iter().position(|v| v == c));
        let opts = versions.clone();
        ui.choice("Installed version", versions, selected, move |a, i| {
            if let Some(v) = opts.get(i).cloned() {
                a.run(
                    "gv",
                    move |e| e.set_game_version(Some(v)),
                    |a, _| {
                        a.resolved = None;
                        a.refresh_setup();
                    },
                );
            }
        });
        let detect = ui.btn("Detect", |a| a.run("gv", |e| e.set_game_version(None), |a, _| a.refresh_setup()));
        ui.buttons(vec![detect]);
    }

    pub fn view_setup(&mut self) -> Ui {
        let mut ui = Ui::new("setup", "Emulator Setup");
        ui.subtitle("Eden is supported now; other emulators can be added as backends.");
        let launch = ui
            .btn("Launch Smash", |a| a.run("launch", |e| e.launch(None), |a, _| a.toast(ToastLevel::Info, "Starting the emulator")))
            .enabled(self.setup.emulator.as_ref().and_then(|e| e.executable.as_ref()).is_some());
        ui.header_action(launch);
        let wizard = ui.btn("Run setup wizard", |a| a.wizard = Some(WizardState { step: 0, mode: SetupMode::Automatic }));
        ui.header_action(wizard);

        ui.heading("Emulator");
        if let Some(m) = self.setup.storage_message.clone() {
            ui.text(format!("SD card: {m}"), if self.setup.storage_ok { Tone::Muted } else { Tone::Danger });
        }
        self.emulator_picker(&mut ui);
        if self.setup.emulator.is_some() {
            ui.heading("Game version");
            self.game_version_picker(&mut ui);
        }
        let notes = self.engine.emulator_notes();
        if !notes.is_empty() {
            ui.heading("Notes");
            for n in notes {
                ui.muted(n);
            }
        }
        ui.heading("Before you start");
        for n in self.engine.setup_instructions("eden") {
            ui.muted(format!("• {n}"));
        }
        ui
    }

    pub fn view_wizard(&mut self) -> Ui {
        let (step, mode) = self.wizard.as_ref().map(|w| (w.step, w.mode)).unwrap_or((0, SetupMode::Automatic));
        let mut ui = Ui::new(format!("wizard:{step}"), "Set up SUMM");
        ui.page.max_width = 900.0;
        ui.subtitle(WIZARD_STEPS.iter().enumerate().map(|(i, s)| if i == step { format!("[{}. {s}]", i + 1) } else { format!("{}. {s}", i + 1) }).collect::<Vec<_>>().join("   "));

        match step {
            0 => {
                ui.title("Welcome to SUMM");
                ui.muted("SUMM installs mods and mod frameworks into your emulator's virtual SD card, tracks every file it writes, and can undo any change. It never touches your saves, keys, firmware or emulator settings.");
                ui.muted("You need your own legally dumped copy of Super Smash Bros. Ultimate and an emulator set up to run it. SUMM does not provide game files, firmware or keys.");
                for (m, title, text) in [
                    (SetupMode::Automatic, "Automatic", "Detects your emulator and game version and picks framework versions known to work together."),
                    (SetupMode::Advanced, "Advanced", "Choose the emulator folder, game version and each framework version yourself, with compatibility shown for each."),
                ] {
                    let b = ui
                        .btn(if mode == m { "Chosen" } else { "Choose" }, move |a| {
                            a.fw_mode = m;
                            if let Some(w) = &mut a.wizard {
                                w.mode = m;
                            }
                        })
                        .selected(mode == m);
                    ui.card(Card::new(title).muted(text).border_if(mode == m, Tone::Accent).action(b));
                }
            }
            1 => {
                ui.heading("Choose your emulator");
                self.emulator_picker(&mut ui);
            }
            2 => {
                ui.heading("Confirm the game version");
                self.game_version_picker(&mut ui);
            }
            _ => {
                ui.heading("Install mod frameworks");
                ui.muted("ARCropolis loads mods from ultimate/mods. It needs a code loader (Skyline or Ozone). You can skip this and install frameworks later.");
                self.candidates(&mut ui);
            }
        }

        let can_next = match step {
            1 => self.setup.emulator.is_some() && self.setup.storage_ok,
            2 => self.setup.game_version.is_some(),
            _ => true,
        };
        let last = step + 1 == WIZARD_STEPS.len();
        let skip = ui.btn("Skip setup", |a| a.finish_wizard());
        ui.page.footer_left.push(skip);
        let back = ui
            .btn("Back", |a| {
                if let Some(w) = &mut a.wizard {
                    w.step = w.step.saturating_sub(1);
                }
            })
            .enabled(step > 0);
        let next = ui
            .btn(if last { "Finish" } else { "Next" }, move |a| {
                if last {
                    a.finish_wizard();
                    return;
                }
                let next = step + 1;
                if let Some(w) = &mut a.wizard {
                    w.step = next;
                }
                match next {
                    1 if a.discovered.is_empty() => a.scan_emulators(),
                    3 => {
                        a.load_frameworks();
                        a.load_resolved();
                    }
                    _ => {}
                }
            })
            .primary()
            .enabled(can_next);
        ui.page.footer_right.push(back);
        ui.page.footer_right.push(next);
        ui
    }

    fn finish_wizard(&mut self) {
        self.run(
            "complete-setup",
            |e| e.complete_setup(),
            |a, _| {
                a.wizard = None;
                a.refresh_setup();
                a.go(if a.setup.emulator.is_some() { Section::Discover } else { Section::Setup });
            },
        );
    }
}
