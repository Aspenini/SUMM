//! Settings.

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme, Selectable, Sizable, h_flex, v_flex};
use summ_engine::summ_core::model::*;

use crate::app::{SummApp, ToastLevel, card, header, muted, small_button};

impl SummApp {
    pub fn save_settings(&mut self, s: AppSettings, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let theme_changed = s.theme != self.settings.theme;
        match self.engine.set_settings(s.clone()) {
            Ok(()) => {
                self.settings = s;
                if theme_changed {
                    crate::apply_theme(self.settings.theme, window, cx);
                }
            }
            Err(e) => self.toast(ToastLevel::Error, crate::app::friendly(&e)),
        }
        cx.notify();
    }

    fn row(&self, title: &str, detail: &str, control: AnyElement, cx: &App) -> impl IntoElement {
        h_flex()
            .gap_4()
            .py_2()
            .child(v_flex().flex_1().child(div().font_weight(FontWeight::MEDIUM).child(title.to_string())).child(muted(detail.to_string(), cx)))
            .child(control)
    }

    pub fn render_settings(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let s = self.settings.clone();
        let t = cx.theme().clone();

        let mut themes = h_flex().gap_1();
        for (i, (mode, label)) in [(ThemeMode::System, "System"), (ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark"), (ThemeMode::Oled, "OLED black")].into_iter().enumerate() {
            let sel = s.theme == mode;
            themes = themes.child(Button::new(("theme", i)).small().when(!sel, |b| b.ghost()).selected(sel).label(label).on_click(cx.listener(move |this, _, window, cx| {
                let mut s = this.settings.clone();
                s.theme = mode;
                this.save_settings(s, Some(window), cx);
            })));
        }
        let mut mature = h_flex().gap_1();
        for (i, (mode, label)) in [(MatureFilter::Hide, "Hide"), (MatureFilter::Blur, "Hide previews"), (MatureFilter::Show, "Show")].into_iter().enumerate() {
            let sel = s.mature_filter == mode;
            mature = mature.child(Button::new(("mature", i)).small().when(!sel, |b| b.ghost()).selected(sel).label(label).on_click(cx.listener(move |this, _, _, cx| {
                let mut s = this.settings.clone();
                s.mature_filter = mode;
                this.save_settings(s, None, cx);
                this.discover.results = None;
                this.load_discover(cx);
            })));
        }
        let stepper = |id: &'static str, value: u32, min: u32, max: u32, apply: fn(&mut AppSettings, u32), cx: &mut Context<Self>| {
            h_flex()
                .gap_2()
                .items_center()
                .child(small_button(format!("{id}-dec"), "−").on_click(cx.listener(move |this, _, _, cx| {
                    let mut s = this.settings.clone();
                    apply(&mut s, value.saturating_sub(1).max(min));
                    this.save_settings(s, None, cx);
                })))
                .child(div().w(px(32.)).text_center().child(value.to_string()))
                .child(small_button(format!("{id}-inc"), "+").on_click(cx.listener(move |this, _, _, cx| {
                    let mut s = this.settings.clone();
                    apply(&mut s, (value + 1).min(max));
                    this.save_settings(s, None, cx);
                })))
        };
        let concurrency = stepper("conc", s.max_concurrent_downloads, 1, 8, |s, v| s.max_concurrent_downloads = v, cx);
        let keep = stepper("keep", s.keep_completed_downloads_days, 1, 90, |s, v| s.keep_completed_downloads_days = v, cx);
        let toggle = |id: &'static str, value: bool, apply: fn(&mut AppSettings, bool), cx: &mut Context<Self>| {
            Switch::new(id).checked(value).on_click(cx.listener(move |this, v: &bool, _, cx| {
                let mut s = this.settings.clone();
                apply(&mut s, *v);
                this.save_settings(s, None, cx);
            }))
        };
        let updates = toggle("check-updates", s.check_mod_updates, |s, v| s.check_mod_updates = v, cx);
        let experimental = toggle("experimental", s.allow_experimental, |s, v| s.allow_experimental = v, cx);
        let bundled = toggle("bundled", s.skip_bundled_loaders, |s, v| s.skip_bundled_loaders = v, cx);
        let paths = self.engine.paths().clone();

        v_flex()
            .size_full()
            .child(header("Settings", None, vec![], cx))
            .child(
                v_flex()
                    .id("settings-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_6()
                    .py_4()
                    .gap_4()
                    .child(
                        card(cx)
                            .child(self.row("Theme", "Ctrl+1…8 switch sections, Ctrl+F searches, F5 refreshes, Esc goes back. Controllers: D-pad/stick move, A selects, B goes back, LT/RT change section.", themes.into_any_element(), cx))
                            .child(self.row("Mature content", "Follows GameBanana's content warnings.", mature.into_any_element(), cx)),
                    )
                    .child(
                        card(cx)
                            .child(self.row("Parallel downloads", "How many files download at the same time.", concurrency.into_any_element(), cx))
                            .child(self.row("Keep finished downloads (days)", "Completed archives are removed after this many days.", keep.into_any_element(), cx))
                            .child(self.row("Check for mod updates", "Compare installed GameBanana mods with their latest files.", updates.into_any_element(), cx)),
                    )
                    .child(
                        card(cx)
                            .child(self.row("Offer experimental frameworks", "Show framework versions whose compatibility is not confirmed. Automatic setup may then choose them when nothing better is known.", experimental.into_any_element(), cx))
                            .child(self.row("Skip loaders bundled in mods", "Leave out Skyline/Ozone/ARCropolis copies included in mod archives; manage them in Frameworks instead.", bundled.into_any_element(), cx)),
                    )
                    .child(
                        card(cx)
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Compatibility manifest"))
                            .child(muted(format!("Revision {} · {}", self.engine.manifest_revision(), self.engine.manifest_source()), cx))
                            .child(muted("Optional: an HTTPS folder that serves newer frameworks.json, compatibility.json and emulators.json. Older revisions are refused.", cx))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(div().flex_1().child(Input::new(&self.manifest_url)))
                                    .child(small_button("manifest-save", "Save").on_click(cx.listener(|this, _, _, cx| {
                                        let url = this.manifest_url.read(cx).value().trim().to_string();
                                        let mut s = this.settings.clone();
                                        s.remote_manifest_url = (!url.is_empty()).then_some(url);
                                        this.save_settings(s, None, cx);
                                    })))
                                    .child(small_button("manifest-refresh", "Update now").on_click(cx.listener(|this, _, _, cx| {
                                        this.run("manifests", cx, |e| e.refresh_manifests(), |this, rev, cx| {
                                            this.toast(ToastLevel::Success, format!("Compatibility manifest at revision {rev}"));
                                            this.resolved = None;
                                            this.load_frameworks(cx);
                                        });
                                    }))),
                            ),
                    )
                    .child(
                        card(cx)
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Storage"))
                            .child(muted(format!("Data: {}", paths.data_dir.display()), cx))
                            .child(muted(format!("Downloads: {}", paths.downloads_dir.display()), cx))
                            .child(muted(format!("Cache: {}", paths.cache_dir.display()), cx))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(small_button("open-data", "Open data folder").on_click(move |_, _, _| {
                                        let _ = summ_engine::open_external(&paths.data_dir.to_string_lossy());
                                    }))
                                    .child(small_button("cleanup", "Clean up cache and old downloads").on_click(cx.listener(|this, _, _, cx| {
                                        this.run("cleanup", cx, |e| e.cleanup(), |this, msg, _| this.toast(ToastLevel::Success, msg));
                                    })))
                                    .child(Button::new("reset-setup").small().danger().ghost().label("Run setup again").on_click(cx.listener(|this, _, _, cx| {
                                        this.run("reset", cx, |e| e.reset_setup(), |this, _, cx| {
                                            this.wizard = Some(crate::app::WizardState { step: 0, mode: SetupMode::Automatic });
                                            cx.notify();
                                        });
                                    }))),
                            ),
                    )
                    .child(div().text_xs().text_color(t.muted_foreground).child(format!("SUMM {} — not affiliated with Nintendo, GameBanana or any emulator project.", env!("CARGO_PKG_VERSION")))),
            ).into_any_element()
    }
}
