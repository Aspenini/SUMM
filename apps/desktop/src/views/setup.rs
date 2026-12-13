//! Emulator setup and the first-run wizard.

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;
use gpui_component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use summ_engine::summ_core::model::*;

use crate::app::{Section, SummApp, ToastLevel, WizardState, card, header, muted, small_button};

const WIZARD_STEPS: [&str; 4] = ["Welcome", "Emulator", "Game version", "Frameworks"];

fn location(e: &EmulatorInstall) -> String {
    match &e.sdmc {
        StorageLocation::LocalPath { path } => path.clone(),
        StorageLocation::AndroidTree { tree_uri, sdmc_subpath } => format!("{tree_uri} / {sdmc_subpath}"),
        StorageLocation::Unset => "SD card location unknown".into(),
    }
}

impl SummApp {
    pub fn use_emulator(&mut self, install: EmulatorInstall, cx: &mut Context<Self>) {
        self.run(
            "set-emulator",
            cx,
            move |e| {
                let s = e.set_active_emulator(install)?;
                let g = e.game_version().ok();
                Ok((s, g))
            },
            |this, (s, g), cx| {
                let ok = s.storage_ok;
                let msg = s.storage_message.clone();
                this.setup = s;
                this.game_detection = g;
                this.saved_emulators = this.engine.saved_emulators();
                if ok {
                    this.toast(ToastLevel::Success, "Emulator selected");
                } else {
                    this.toast(ToastLevel::Error, msg.unwrap_or_else(|| "The SD card folder is not writable".into()));
                }
                this.mods.clear();
                this.frameworks.clear();
                this.resolved = None;
                this.refresh_setup(cx);
            },
        );
    }

    fn scan_emulators(&mut self, cx: &mut Context<Self>) {
        self.run("scan", cx, |e| Ok(e.discover_emulators()), |this, d, _| {
            if d.is_empty() {
                this.toast(ToastLevel::Info, "No emulator found automatically. Choose its folder or executable below.");
            }
            this.discovered = d;
        });
    }

    fn use_path(&mut self, path: String, cx: &mut Context<Self>) {
        let path = path.trim().to_string();
        if path.is_empty() {
            return;
        }
        self.run("from-path", cx, move |e| e.emulator_from_path("eden", &path), |this, inst, cx| this.use_emulator(inst, cx));
    }

    fn render_emulator_picker(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let current = self.setup.emulator.clone();
        let mut list = v_flex().gap_2();
        let mut all = self.discovered.clone();
        for s in &self.saved_emulators {
            if !all.iter().any(|d| d.id == s.id) {
                all.push(s.clone());
            }
        }
        for (i, e) in all.into_iter().enumerate() {
            let active = current.as_ref().map(|c| &c.id) == Some(&e.id);
            let inst = e.clone();
            list = list.child(
                card(cx)
                    .when(active, |c| c.border_color(t.primary))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .child(div().font_weight(FontWeight::MEDIUM).child(format!(
                                        "{} {}{}{}",
                                        e.display_name,
                                        e.version.clone().unwrap_or_else(|| "(version unknown)".into()),
                                        e.variant.as_ref().map(|v| format!(" · {v}")).unwrap_or_default(),
                                        if e.portable { " · portable" } else { "" }
                                    )))
                                    .child(muted(format!("SD card: {}", location(&e)), cx))
                                    .when_some(e.executable.clone(), |d, x| d.child(muted(format!("Executable: {x}"), cx)))
                                    .child(muted(format!("Found via {}", e.detection_source), cx)),
                            )
                            .child(
                                Button::new(("use-emu", i))
                                    .small()
                                    .when(!active, |b| b.primary())
                                    .selected(active)
                                    .label(if active { "In use" } else { "Use this" })
                                    .disabled(active || self.is_busy("set-emulator"))
                                    .on_click(cx.listener(move |this, _, _, cx| this.use_emulator(inst.clone(), cx))),
                            ),
                    ),
            );
        }
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(small_button("scan-emus", "Detect emulators").disabled(self.is_busy("scan")).on_click(cx.listener(|this, _, _, cx| this.scan_emulators(cx))))
                    .child(div().w(px(420.)).child(Input::new(&self.path_input)))
                    .child(small_button("use-path", "Use path").on_click(cx.listener(|this, _, _, cx| {
                        let p = this.path_input.read(cx).value().to_string();
                        this.use_path(p, cx);
                    })))
                    .child(small_button("browse-path", "Browse…").on_click(cx.listener(|this, _, _, cx| {
                        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: true, multiple: false, prompt: Some("Select".into()) });
                        this.after_pick(rx, cx, |this, p, cx| this.use_path(p, cx));
                    }))),
            )
            .child(muted("Select Eden's data folder (the one containing sdmc, nand and keys), a portable install's folder, or its executable. SUMM only writes inside the virtual SD card.", cx))
            .child(list).into_any_element()
    }

    fn render_game_version(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let det = self.game_detection.clone();
        let current = self.setup.game_version.clone();
        let mut versions = h_flex().gap_1().flex_wrap();
        for (i, v) in self.engine.known_game_versions().into_iter().enumerate() {
            let selected = current.as_deref() == Some(v.as_str());
            let vv = v.clone();
            versions = versions.child(
                Button::new(("gv", i)).xsmall().when(!selected, |b| b.ghost()).selected(selected).label(v).on_click(cx.listener(move |this, _, _, cx| {
                    let v = vv.clone();
                    this.run("gv", cx, move |e| e.set_game_version(Some(v)), |this, _, cx| {
                        this.resolved = None;
                        this.refresh_setup(cx);
                    });
                })),
            );
        }
        v_flex()
            .gap_2()
            .child(match &det {
                Some(d) if d.version.is_some() => div().child(format!("Detected Smash Ultimate {} ({})", d.version.clone().unwrap_or_default(), d.source)),
                Some(d) => div().text_color(t.warning).child(format!("Game version not detected: {}", d.detail)),
                None => div().text_color(t.warning).child("Game version not detected."),
            })
            .when_some(det.as_ref().map(|d| d.detail.clone()).filter(|s| !s.is_empty()), |d, s| d.child(muted(s, cx)))
            .child(muted("If detection is wrong, pick the installed version (Eden shows it in the game list's Version column). Use \"Detect\" to go back to automatic detection.", cx))
            .child(versions)
            .child(small_button("gv-auto", "Detect").on_click(cx.listener(|this, _, _, cx| {
                this.run("gv", cx, |e| e.set_game_version(None), |this, _, cx| this.refresh_setup(cx));
            }))).into_any_element()
    }

    pub fn render_setup(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let notes = self.engine.emulator_notes();
        let instructions = self.engine.setup_instructions("eden");
        let storage_msg = self.setup.storage_message.clone();
        v_flex()
            .size_full()
            .child(header(
                "Emulator Setup",
                Some("Eden is supported now; other emulators can be added as backends.".into()),
                vec![
                    small_button("launch", "Launch Smash")
                        .disabled(self.setup.emulator.as_ref().and_then(|e| e.executable.as_ref()).is_none())
                        .on_click(cx.listener(|this, _, _, cx| this.run("launch", cx, |e| e.launch(None), |this, _, _| this.toast(ToastLevel::Info, "Starting the emulator"))))
                        .into_any_element(),
                    small_button("wizard", "Run setup wizard")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.wizard = Some(WizardState { step: 0, mode: SetupMode::Automatic });
                            cx.notify();
                        }))
                        .into_any_element(),
                ],
                cx,
            ))
            .child(
                v_flex()
                    .id("setup-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_6()
                    .py_4()
                    .gap_4()
                    .when_some(storage_msg, |d, m| d.child(div().text_sm().text_color(if self.setup.storage_ok { t.muted_foreground } else { t.danger }).child(m)))
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Emulator"))
                    .child(self.render_emulator_picker(cx))
                    .when(self.setup.emulator.is_some(), |d| d.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Game version")).child(self.render_game_version(cx)))
                    .when(!notes.is_empty(), |d| d.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Notes")).children(notes.into_iter().map(|n| muted(n, cx))))
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Before you start"))
                    .children(instructions.into_iter().map(|n| muted(format!("• {n}"), cx))),
            ).into_any_element()
    }

    pub fn render_wizard(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let (step, mode) = self.wizard.as_ref().map(|w| (w.step, w.mode)).unwrap_or((0, SetupMode::Automatic));
        let mut steps = h_flex().gap_2();
        for (i, s) in WIZARD_STEPS.iter().enumerate() {
            steps = steps.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_sm()
                    .when(i == step, |d| d.bg(t.primary).text_color(t.primary_foreground))
                    .when(i != step, |d| d.text_color(t.muted_foreground))
                    .child(format!("{}. {s}", i + 1)),
            );
        }
        let body: AnyElement = match step {
            0 => v_flex()
                .gap_3()
                .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Welcome to SUMM"))
                .child(muted("SUMM installs mods and mod frameworks into your emulator's virtual SD card, tracks every file it writes, and can undo any change. It never touches your saves, keys, firmware or emulator settings.", cx))
                .child(muted("You need your own legally dumped copy of Super Smash Bros. Ultimate and an emulator set up to run it. SUMM does not provide game files, firmware or keys.", cx))
                .child(
                    h_flex()
                        .gap_3()
                        .child(
                            card(cx)
                                .flex_1()
                                .when(mode == SetupMode::Automatic, |c| c.border_color(t.primary))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("Automatic"))
                                .child(muted("Detects your emulator and game version and picks framework versions known to work together.", cx))
                                .child(Button::new("wiz-auto").small().selected(mode == SetupMode::Automatic).label("Choose").on_click(cx.listener(|this, _, _, cx| {
                                    this.fw_mode = SetupMode::Automatic;
                                    if let Some(w) = &mut this.wizard {
                                        w.mode = SetupMode::Automatic;
                                    }
                                    cx.notify();
                                }))),
                        )
                        .child(
                            card(cx)
                                .flex_1()
                                .when(mode == SetupMode::Advanced, |c| c.border_color(t.primary))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("Advanced"))
                                .child(muted("Choose the emulator folder, game version and each framework version yourself, with compatibility shown for each.", cx))
                                .child(Button::new("wiz-adv").small().selected(mode == SetupMode::Advanced).label("Choose").on_click(cx.listener(|this, _, _, cx| {
                                    this.fw_mode = SetupMode::Advanced;
                                    if let Some(w) = &mut this.wizard {
                                        w.mode = SetupMode::Advanced;
                                    }
                                    cx.notify();
                                }))),
                        ),
                )
                .into_any_element(),
            1 => v_flex().gap_3().child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("Choose your emulator")).child(self.render_emulator_picker(cx)).into_any_element(),
            2 => v_flex().gap_3().child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("Confirm the game version")).child(self.render_game_version(cx)).into_any_element(),
            _ => v_flex()
                .gap_3()
                .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("Install mod frameworks"))
                .child(muted("ARCropolis loads mods from ultimate/mods. It needs a code loader (Skyline or Ozone). You can skip this and install frameworks later.", cx))
                .child(self.render_candidates(cx))
                .into_any_element(),
        };
        let can_next = match step {
            1 => self.setup.emulator.is_some() && self.setup.storage_ok,
            2 => self.setup.game_version.is_some(),
            _ => true,
        };
        let last = step + 1 == WIZARD_STEPS.len();
        v_flex()
            .size_full()
            .items_center()
            .child(
                v_flex()
                    .id("wizard-scroll")
                    .w_full()
                    .max_w(px(900.))
                    .flex_1()
                    .overflow_y_scroll()
                    .p_8()
                    .gap_6()
                    .child(steps)
                    .child(body),
            )
            .child(
                h_flex()
                    .w_full()
                    .max_w(px(900.))
                    .px_8()
                    .py_4()
                    .gap_2()
                    .border_t_1()
                    .border_color(t.border)
                    .child(small_button("wiz-skip", "Skip setup").on_click(cx.listener(|this, _, _, cx| this.finish_wizard(cx))))
                    .child(div().flex_1())
                    .child(small_button("wiz-back", "Back").disabled(step == 0).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(w) = &mut this.wizard {
                            w.step = w.step.saturating_sub(1);
                        }
                        cx.notify();
                    })))
                    .child(
                        Button::new("wiz-next")
                            .primary()
                            .label(if last { "Finish" } else { "Next" })
                            .disabled(!can_next)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if last {
                                    this.finish_wizard(cx);
                                    return;
                                }
                                let next = step + 1;
                                if let Some(w) = &mut this.wizard {
                                    w.step = next;
                                }
                                match next {
                                    1 if this.discovered.is_empty() => this.scan_emulators(cx),
                                    3 => {
                                        this.load_frameworks(cx);
                                        this.load_resolved(cx);
                                    }
                                    _ => {}
                                }
                                cx.notify();
                            })),
                    ),
            ).into_any_element()
    }

    fn finish_wizard(&mut self, cx: &mut Context<Self>) {
        self.run("complete-setup", cx, |e| e.complete_setup(), |this, _, cx| {
            this.wizard = None;
            this.refresh_setup(cx);
            this.go(if this.setup.emulator.is_some() { Section::Discover } else { Section::Setup }, cx);
        });
    }
}
