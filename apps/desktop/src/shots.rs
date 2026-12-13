//! Headless screenshots for checking the UI without a display (`--features screenshots`).
//!
//! `SUMM_SHOTS=<script>` runs the app in Slint's software renderer and follows the script:
//!
//! ```text
//! size 1280 820        window size
//! wait 1500            run timers and background work for 1.5 s
//! key Tab | ctrl+2     press a key (Tab, Backtab, Return, Space, Escape, Up, Down, F5, or a character)
//! type hello           type text
//! click 400 300        click at a logical position
//! scroll 700 500 -600  scroll at a position by a logical amount (negative scrolls down)
//! shot discover        save <SUMM_SHOTS_OUT>/discover.png
//! plan C:/mod.zip      open the install plan for an archive (instead of the file dialog)
//! ```

use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType};
use slint::platform::{Key, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{LogicalPosition, PhysicalSize, PlatformError, SharedString};

struct ShotPlatform {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl slint::platform::Platform for ShotPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}

/// Installs the headless platform. Must run before the window is created.
pub fn install() -> Rc<MinimalSoftwareWindow> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    window.set_size(PhysicalSize::new(1280, 820));
    slint::platform::set_platform(Box::new(ShotPlatform { window: window.clone(), start: Instant::now() })).expect("platform already set");
    window
}

fn spin(window: &MinimalSoftwareWindow, ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    loop {
        slint::platform::update_timers_and_animations();
        window.draw_if_needed(|_| {});
        if Instant::now() >= until {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn key_text(name: &str) -> SharedString {
    let k = match name {
        "Tab" => Key::Tab,
        "Backtab" => Key::Backtab,
        "Return" => Key::Return,
        "Space" => Key::Space,
        "Escape" => Key::Escape,
        "Up" => Key::UpArrow,
        "Down" => Key::DownArrow,
        "F5" => Key::F5,
        other => return other.into(),
    };
    k.into()
}

fn press(window: &MinimalSoftwareWindow, text: SharedString) {
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
}

fn save(window: &MinimalSoftwareWindow, path: &std::path::Path) {
    let size = window.size();
    let (w, h) = (size.width as usize, size.height as usize);
    let mut buf = vec![PremultipliedRgbaColor::default(); w * h];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut buf, w);
    });
    let mut img = image::RgbaImage::new(w as u32, h as u32);
    for (i, p) in buf.iter().enumerate() {
        let a = p.alpha.max(1) as u32;
        let un = |c: u8| ((c as u32 * 255 + a / 2) / a).min(255) as u8;
        img.put_pixel((i % w) as u32, (i / w) as u32, image::Rgba([un(p.red), un(p.green), un(p.blue), 255]));
    }
    if let Err(e) = img.save(path) {
        eprintln!("could not save {}: {e}", path.display());
    } else {
        println!("saved {}", path.display());
    }
}

pub fn run(window: &MinimalSoftwareWindow, script: &str, out: &std::path::Path) {
    let _ = std::fs::create_dir_all(out);
    spin(window, 200);
    for line in script.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
        match cmd {
            "size" => {
                let mut it = arg.split_whitespace().filter_map(|v| v.parse::<u32>().ok());
                if let (Some(w), Some(h)) = (it.next(), it.next()) {
                    window.set_size(PhysicalSize::new(w, h));
                    window.dispatch_event(WindowEvent::Resized { size: slint::LogicalSize::new(w as f32, h as f32) });
                }
            }
            "wait" => spin(window, arg.parse().unwrap_or(500)),
            "key" => {
                if let Some(c) = arg.strip_prefix("ctrl+") {
                    let ctrl: SharedString = Key::Control.into();
                    window.dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
                    press(window, key_text(c));
                    window.dispatch_event(WindowEvent::KeyReleased { text: ctrl });
                } else {
                    press(window, key_text(arg));
                }
                spin(window, 60);
            }
            "type" => {
                for c in arg.chars() {
                    press(window, c.to_string().into());
                }
                spin(window, 60);
            }
            "click" => {
                let mut it = arg.split_whitespace().filter_map(|v| v.parse::<f32>().ok());
                if let (Some(x), Some(y)) = (it.next(), it.next()) {
                    let position = LogicalPosition::new(x, y);
                    window.dispatch_event(WindowEvent::PointerMoved { position });
                    window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
                    window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
                    spin(window, 60);
                }
            }
            "scroll" => {
                let mut it = arg.split_whitespace().filter_map(|v| v.parse::<f32>().ok());
                if let (Some(x), Some(y), Some(dy)) = (it.next(), it.next(), it.next()) {
                    window.dispatch_event(WindowEvent::PointerScrolled { position: LogicalPosition::new(x, y), delta_x: 0.0, delta_y: dy });
                    spin(window, 60);
                }
            }
            "shot" => save(window, &out.join(format!("{arg}.png"))),
            "plan" => {
                let path = arg.to_string();
                crate::app::with_app(move |a| a.plan_local(path));
                spin(window, 60);
            }
            other => eprintln!("unknown command {other}"),
        }
    }
}
