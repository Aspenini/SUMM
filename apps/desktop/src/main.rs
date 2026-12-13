//! SUMM desktop application.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

slint::include_modules!();

mod app;
mod gamepad;
mod images;
#[cfg(feature = "screenshots")]
mod shots;
mod ui;
mod views;

use std::time::Duration;

use summ_engine::{AppPaths, Engine, EngineConfig};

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

    #[cfg(feature = "screenshots")]
    let shots = std::env::var("SUMM_SHOTS").ok().map(|script| (shots::install(), script));

    let window = match AppWindow::new() {
        Ok(w) => w,
        Err(e) => {
            eprintln!("could not open the window: {e}");
            std::process::exit(1);
        }
    };
    app::App::install(engine, pad, &window);

    // Engine events, controller input and toast expiry.
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(50), || app::with_app(|a| a.pump()));

    #[cfg(feature = "screenshots")]
    if let Some((headless, script)) = shots {
        let script = std::fs::read_to_string(&script).expect("SUMM_SHOTS script");
        let out = std::path::PathBuf::from(std::env::var("SUMM_SHOTS_OUT").unwrap_or_else(|_| "shots".into()));
        let _ = window.show();
        shots::run(&headless, &script, &out);
        return;
    }

    if let Err(e) = window.run() {
        eprintln!("SUMM stopped with an error: {e}");
        std::process::exit(1);
    }
}
