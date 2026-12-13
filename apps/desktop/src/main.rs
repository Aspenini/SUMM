//! SUMM desktop application.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod assets;
mod gamepad;
mod views;

use gpui::*;
use gpui_component::{Root, Theme};
use summ_engine::summ_core::model::ThemeMode;
use summ_engine::{AppPaths, Engine, EngineConfig};

/// Applies a SUMM theme. OLED is the dark theme with pure black surfaces.
pub fn apply_theme(mode: ThemeMode, window: Option<&mut Window>, cx: &mut App) {
    match mode {
        ThemeMode::System => Theme::sync_system_appearance(window, cx),
        ThemeMode::Light => Theme::change(gpui_component::ThemeMode::Light, window, cx),
        ThemeMode::Dark | ThemeMode::Oled => Theme::change(gpui_component::ThemeMode::Dark, window, cx),
    }
    if mode == ThemeMode::Oled {
        let t = Theme::global_mut(cx);
        let black = hsla(0., 0., 0., 1.);
        t.colors.background = black;
        t.colors.sidebar = black;
        t.colors.popover = hsla(0., 0., 0.06, 1.);
        t.colors.title_bar = black;
        t.colors.tab_bar = black;
        t.colors.list = black;
        t.colors.table = black;
    }
    cx.refresh_windows();
}

fn main() {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())).init();

    let engine = match AppPaths::for_desktop().and_then(|paths| Engine::new(EngineConfig { paths, os: summ_engine::summ_core::OsKind::current() }, None)) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("SUMM could not start: {e}");
            std::process::exit(1);
        }
    };
    let pad = gamepad::start();

    Application::new().with_assets(assets::Assets).run(move |cx: &mut App| {
        gpui_component::init(cx);
        app::bind_keys(cx);
        let theme = engine.settings().theme;
        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("SUMM — Smash Ultimate Mod Manager".into()), ..Default::default() }),
            window_min_size: Some(size(px(900.), px(600.))),
            app_id: Some("dev.summ.desktop".into()),
            ..Default::default()
        };
        let engine = engine.clone();
        let res = cx.open_window(opts, move |window, cx| {
            apply_theme(theme, Some(window), cx);
            let view = cx.new(|cx| app::SummApp::new(engine, pad, window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        });
        if let Err(e) = res {
            eprintln!("could not open the window: {e}");
            cx.quit();
        }
        cx.activate(true);
    });
}
