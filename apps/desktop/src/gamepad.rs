//! Controller input. A background thread reads gamepads through gilrs and forwards
//! navigation commands to the UI thread, which turns them into key presses.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use gilrs::{Axis, Button, EventType, Gilrs};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadCommand {
    /// Focus the previous / next control (Shift+Tab / Tab).
    Prev,
    Next,
    /// Arrow keys, for lists and open drop-downs.
    Up,
    Down,
    Activate,
    Back,
    PrevSection,
    NextSection,
    Search,
    Refresh,
    Menu,
}

/// Starts the reader. Returns `None` when no gamepad backend is available.
pub fn start() -> Option<Receiver<PadCommand>> {
    let (tx, rx) = channel();
    let ok = std::thread::Builder::new()
        .name("summ-gamepad".into())
        .spawn(move || run(tx))
        .is_ok();
    ok.then_some(rx)
}

fn run(tx: Sender<PadCommand>) {
    let mut gilrs = match Gilrs::new() {
        Ok(g) => g,
        Err(e) => {
            tracing::info!("controller support unavailable: {e}");
            return;
        }
    };
    // Left stick: emit once when crossing the threshold, then repeat while held.
    let mut held: Option<(PadCommand, Instant)> = None;
    loop {
        while let Some(ev) = gilrs.next_event_blocking(Some(Duration::from_millis(50))) {
            let cmd = match ev.event {
                EventType::ButtonPressed(b, _) => match b {
                    Button::DPadUp | Button::DPadLeft => Some(PadCommand::Prev),
                    Button::DPadDown | Button::DPadRight => Some(PadCommand::Next),
                    Button::South => Some(PadCommand::Activate),
                    Button::East => Some(PadCommand::Back),
                    Button::LeftTrigger => Some(PadCommand::PrevSection),
                    Button::RightTrigger => Some(PadCommand::NextSection),
                    Button::North => Some(PadCommand::Search),
                    Button::West => Some(PadCommand::Refresh),
                    Button::Start => Some(PadCommand::Menu),
                    _ => None,
                },
                EventType::AxisChanged(Axis::RightStickY, v, _) => {
                    let dir = if v > 0.6 { Some(PadCommand::Up) } else if v < -0.6 { Some(PadCommand::Down) } else { None };
                    match dir {
                        Some(d) if held.map(|(h, _)| h) != Some(d) => {
                            held = Some((d, Instant::now()));
                            Some(d)
                        }
                        None if matches!(held, Some((PadCommand::Up | PadCommand::Down, _))) => {
                            held = None;
                            None
                        }
                        _ => None,
                    }
                }
                EventType::AxisChanged(Axis::LeftStickY, v, _) => {
                    let dir = if v > 0.6 { Some(PadCommand::Prev) } else if v < -0.6 { Some(PadCommand::Next) } else { None };
                    match dir {
                        Some(d) if held.map(|(h, _)| h) != Some(d) => {
                            held = Some((d, Instant::now()));
                            Some(d)
                        }
                        None if matches!(held, Some((PadCommand::Prev | PadCommand::Next, _))) => {
                            held = None;
                            None
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(c) = cmd {
                if tx.send(c).is_err() {
                    return;
                }
            }
        }
        if let Some((d, since)) = held {
            if since.elapsed() > Duration::from_millis(350) {
                if tx.send(d).is_err() {
                    return;
                }
                held = Some((d, Instant::now() - Duration::from_millis(220)));
            }
        }
    }
}
