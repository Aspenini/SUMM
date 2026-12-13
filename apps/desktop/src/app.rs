//! Application shell: navigation, background work, events, toasts and shortcuts.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{ActiveTheme, Selectable, Sizable, h_flex, v_flex};
use summ_engine::summ_core::model::*;
use summ_engine::summ_core::{Result as SResult, SummError};
use summ_engine::{Engine, EventListener, UnmanagedItem};

use crate::gamepad::PadCommand;

actions!(
    summ,
    [GoDiscover, GoMods, GoProfiles, GoDownloads, GoFrameworks, GoSetup, GoSettings, GoDiagnostics, FocusSearch, Refresh, Back, NextSection, PrevSection]
);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Summ");
    cx.bind_keys([
        KeyBinding::new("ctrl-1", GoDiscover, ctx),
        KeyBinding::new("ctrl-2", GoMods, ctx),
        KeyBinding::new("ctrl-3", GoProfiles, ctx),
        KeyBinding::new("ctrl-4", GoDownloads, ctx),
        KeyBinding::new("ctrl-5", GoFrameworks, ctx),
        KeyBinding::new("ctrl-6", GoSetup, ctx),
        KeyBinding::new("ctrl-7", GoSettings, ctx),
        KeyBinding::new("ctrl-8", GoDiagnostics, ctx),
        KeyBinding::new("ctrl-f", FocusSearch, ctx),
        KeyBinding::new("f5", Refresh, ctx),
        KeyBinding::new("ctrl-r", Refresh, ctx),
        KeyBinding::new("escape", Back, ctx),
        KeyBinding::new("ctrl-tab", NextSection, ctx),
        KeyBinding::new("ctrl-shift-tab", PrevSection, ctx),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Discover,
    Mods,
    Profiles,
    Downloads,
    Frameworks,
    Setup,
    Settings,
    Diagnostics,
}

impl Section {
    pub const ALL: [Section; 8] =
        [Section::Discover, Section::Mods, Section::Profiles, Section::Downloads, Section::Frameworks, Section::Setup, Section::Settings, Section::Diagnostics];

    pub fn label(self) -> &'static str {
        match self {
            Section::Discover => "Discover",
            Section::Mods => "Installed Mods",
            Section::Profiles => "Profiles",
            Section::Downloads => "Downloads",
            Section::Frameworks => "Frameworks",
            Section::Setup => "Emulator Setup",
            Section::Settings => "Settings",
            Section::Diagnostics => "Diagnostics",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Success,
    Error,
}

pub struct Toast {
    pub id: u64,
    pub level: ToastLevel,
    pub text: String,
    pub at: Instant,
}

struct Forwarder(std::sync::Mutex<std::sync::mpsc::Sender<EngineEvent>>);

impl EventListener for Forwarder {
    fn on_event(&self, event: EngineEvent) {
        if let Ok(tx) = self.0.lock() {
            let _ = tx.send(event);
        }
    }
}

/// Discover view state.
pub struct DiscoverState {
    pub feed: GbFeed,
    pub category: Option<GbCategory>,
    pub query: Option<String>,
    pub page: u32,
    pub results: Option<GbPage>,
    pub categories: Vec<GbCategory>,
    pub detail: Option<GbModDetails>,
    pub listing: Option<(u64, Vec<String>)>,
    pub revealed: HashSet<u64>,
}

pub struct WizardState {
    pub step: usize,
    pub mode: SetupMode,
}

pub struct SummApp {
    pub engine: Arc<Engine>,
    pub section: Section,
    pub focus: FocusHandle,
    pub busy: BTreeMap<String, String>,
    pub tasks: BTreeMap<String, (String, u64, u64, String)>,
    pub toasts: Vec<Toast>,
    next_toast: u64,

    pub setup: SetupState,
    pub discovered: Vec<EmulatorInstall>,
    pub saved_emulators: Vec<EmulatorInstall>,
    pub game_detection: Option<GameVersionDetection>,
    pub wizard: Option<WizardState>,

    pub discover: DiscoverState,
    pub thumbs: HashMap<String, PathBuf>,
    pub thumb_pending: HashSet<String>,

    pub mods: Vec<InstalledModView>,
    pub mod_sort: usize,
    pub selected_mod: Option<String>,
    pub mod_files: Option<Vec<ModFileView>>,
    pub relations: Vec<ModRelationView>,
    pub conflicts: Vec<ConflictView>,
    pub unmanaged: Vec<UnmanagedItem>,

    pub plan: Option<InstallPlanView>,
    pub plan_confirm: bool,
    pub plan_layout: Vec<LayoutEntry>,

    pub profiles: Vec<ProfileView>,
    pub last_import: Option<ProfileImportResult>,
    pub downloads: Vec<DownloadView>,
    pub frameworks: Vec<FrameworkStatus>,
    pub resolved: Option<ResolvedSetup>,
    pub fw_mode: SetupMode,
    pub fw_choice: BTreeMap<String, String>,
    pub fw_extra: Vec<String>,
    pub replace_manual: bool,
    pub settings: AppSettings,
    pub diagnostics: Option<DiagnosticsReport>,

    pub search_input: Entity<InputState>,
    pub mod_filter: Entity<InputState>,
    pub path_input: Entity<InputState>,
    pub profile_name: Entity<InputState>,
    pub profile_ws: Entity<InputState>,
    pub import_input: Entity<InputState>,
    pub manifest_url: Entity<InputState>,
    pub plan_name: Entity<InputState>,
    pub plan_folders: HashMap<String, Entity<InputState>>,

    dirty_library: bool,
    dirty_frameworks: bool,
    dirty_profiles: bool,
    _subs: Vec<Subscription>,
}

impl SummApp {
    pub fn new(engine: Arc<Engine>, pad: Option<Receiver<PadCommand>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = channel();
        engine.set_listener(Arc::new(Forwarder(std::sync::Mutex::new(tx))));
        let input = |window: &mut Window, cx: &mut Context<Self>, ph: &str| {
            let ph = ph.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(ph))
        };
        let search_input = input(window, cx, "Search GameBanana (Enter)");
        let mod_filter = input(window, cx, "Filter installed mods");
        let path_input = input(window, cx, "Folder or emulator executable path");
        let profile_name = input(window, cx, "New profile name");
        let profile_ws = input(window, cx, "ARCropolis workspace (optional)");
        let import_input = cx.new(|cx| InputState::new(window, cx).multi_line(true).placeholder("Paste an exported profile (JSON) here"));
        let settings = engine.settings();
        let manifest_url = cx.new(|cx| {
            let s = InputState::new(window, cx).placeholder("https://… (folder containing frameworks.json, compatibility.json, emulators.json)");
            match &settings.remote_manifest_url {
                Some(u) => s.default_value(u.clone()),
                None => s,
            }
        });
        let plan_name = input(window, cx, "Mod name");

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(&search_input, window, |this, state, ev: &InputEvent, _w, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                let q = state.read(cx).value().trim().to_string();
                if q.len() >= 2 {
                    this.discover.query = Some(q);
                    this.discover.category = None;
                    this.discover.page = 1;
                    this.load_discover(cx);
                }
            }
        }));
        subs.push(cx.subscribe_in(&mod_filter, window, |_, _, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev {
                cx.notify();
            }
        }));

        let setup = engine.setup_state();
        let wizard = (!setup.completed).then_some(WizardState { step: 0, mode: SetupMode::Automatic });
        let mut app = SummApp {
            section: if setup.completed { Section::Discover } else { Section::Setup },
            engine,
            focus: cx.focus_handle(),
            busy: BTreeMap::new(),
            tasks: BTreeMap::new(),
            toasts: Vec::new(),
            next_toast: 0,
            setup,
            discovered: Vec::new(),
            saved_emulators: Vec::new(),
            game_detection: None,
            wizard,
            discover: DiscoverState {
                feed: GbFeed::Featured,
                category: None,
                query: None,
                page: 1,
                results: None,
                categories: vec![],
                detail: None,
                listing: None,
                revealed: HashSet::new(),
            },
            thumbs: HashMap::new(),
            thumb_pending: HashSet::new(),
            mods: vec![],
            mod_sort: 0,
            selected_mod: None,
            mod_files: None,
            relations: vec![],
            conflicts: vec![],
            unmanaged: vec![],
            plan: None,
            plan_confirm: false,
            plan_layout: vec![],
            profiles: vec![],
            last_import: None,
            downloads: vec![],
            frameworks: vec![],
            resolved: None,
            fw_mode: SetupMode::Automatic,
            fw_choice: BTreeMap::new(),
            fw_extra: vec![],
            replace_manual: false,
            settings,
            diagnostics: None,
            search_input,
            mod_filter,
            path_input,
            profile_name,
            profile_ws,
            import_input,
            manifest_url,
            plan_name,
            plan_folders: HashMap::new(),
            dirty_library: true,
            dirty_frameworks: true,
            dirty_profiles: true,
            _subs: subs,
        };
        app.downloads = app.engine.downloads();
        app.refresh_setup(cx);
        app.load_discover(cx);
        app.start_pump(rx, pad, window, cx);
        app.focus.focus(window);
        app
    }

    // ---------------------------------------------------------------- background work

    /// Runs `work` on a background thread, then `done` on the UI thread. Errors become toasts.
    pub fn run<T: Send + 'static>(
        &mut self,
        key: &str,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Engine) -> SResult<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let key = key.to_string();
        self.busy.insert(key.clone(), String::new());
        let engine = self.engine.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { work(&engine) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy.remove(&key);
                match r {
                    Ok(v) => done(this, v, cx),
                    Err(e) => this.toast(ToastLevel::Error, friendly(&e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn is_busy(&self, key: &str) -> bool {
        self.busy.contains_key(key)
    }

    pub fn toast(&mut self, level: ToastLevel, text: impl Into<String>) {
        let text = text.into();
        // The same failure can arrive twice (task event and call result): show it once.
        if let Some(existing) = self.toasts.iter_mut().find(|t| t.level == level && t.text == text) {
            existing.at = Instant::now();
            return;
        }
        self.next_toast += 1;
        self.toasts.push(Toast { id: self.next_toast, level, text, at: Instant::now() });
        if self.toasts.len() > 5 {
            self.toasts.remove(0);
        }
    }

    pub fn toast_all(&mut self, level: ToastLevel, lines: Vec<String>) {
        for l in lines.into_iter().take(4) {
            self.toast(level, l);
        }
    }

    fn start_pump(&mut self, rx: Receiver<EngineEvent>, pad: Option<Receiver<PadCommand>>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(80)).await;
                let events: Vec<EngineEvent> = rx.try_iter().collect();
                let pads: Vec<PadCommand> = pad.as_ref().map(|p| p.try_iter().collect()).unwrap_or_default();
                let alive = this.update_in(cx, |this, window, cx| {
                    let mut changed = false;
                    for e in events {
                        this.on_engine_event(e);
                        changed = true;
                    }
                    for p in pads {
                        this.on_pad(p, window, cx);
                        changed = true;
                    }
                    let before = this.toasts.len();
                    this.toasts.retain(|t| t.at.elapsed() < Duration::from_secs(if t.level == ToastLevel::Error { 9 } else { 5 }));
                    if before != this.toasts.len() {
                        changed = true;
                    }
                    if this.dirty_library || this.dirty_frameworks || this.dirty_profiles {
                        this.refresh_dirty(cx);
                    }
                    if changed {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_engine_event(&mut self, e: EngineEvent) {
        match e {
            EngineEvent::DownloadChanged { download } => {
                let finished = download.state == DownloadState::Completed && self.downloads.iter().any(|d| d.id == download.id && d.state != DownloadState::Completed);
                // Framework assets are installed by the framework installer itself; only mod
                // downloads wait for the user in Downloads.
                if finished && download.gb_mod_id.is_some() {
                    self.toast(ToastLevel::Success, format!("Downloaded {} — install it from Downloads", download.label));
                }
                match self.downloads.iter_mut().find(|d| d.id == download.id) {
                    Some(d) => *d = download,
                    None => self.downloads.insert(0, download),
                }
            }
            EngineEvent::TaskProgress { task_id, label, done, total, message } => {
                self.tasks.insert(task_id, (label, done, total, message));
            }
            EngineEvent::TaskFinished { task_id, ok, message } => {
                self.tasks.remove(&task_id);
                if !ok && !message.is_empty() {
                    self.toast(ToastLevel::Error, message);
                }
            }
            EngineEvent::LibraryChanged => self.dirty_library = true,
            EngineEvent::FrameworksChanged => self.dirty_frameworks = true,
            EngineEvent::ProfilesChanged => self.dirty_profiles = true,
            EngineEvent::Log { .. } => {}
        }
    }

    fn on_pad(&mut self, p: PadCommand, window: &mut Window, cx: &mut Context<Self>) {
        match p {
            PadCommand::Prev => window.focus_prev(),
            PadCommand::Next => window.focus_next(),
            PadCommand::Activate => {
                if let Ok(k) = Keystroke::parse("enter") {
                    window.dispatch_keystroke(k, cx);
                }
            }
            PadCommand::Back => self.back(window, cx),
            PadCommand::PrevSection => self.cycle_section(-1, window, cx),
            PadCommand::NextSection => self.cycle_section(1, window, cx),
            PadCommand::Search => {
                self.go(Section::Discover, cx);
                self.search_input.update(cx, |s, cx| s.focus(window, cx));
            }
            PadCommand::Refresh => self.refresh_section(cx),
            PadCommand::Menu => self.go(Section::Settings, cx),
        }
    }

    fn refresh_dirty(&mut self, cx: &mut Context<Self>) {
        if self.setup.emulator.is_none() {
            return;
        }
        if std::mem::take(&mut self.dirty_library) {
            self.load_mods(cx);
        }
        if std::mem::take(&mut self.dirty_frameworks) {
            self.load_frameworks(cx);
        }
        if std::mem::take(&mut self.dirty_profiles) {
            self.load_profiles(cx);
        }
    }

    // ---------------------------------------------------------------- navigation

    pub fn go(&mut self, s: Section, cx: &mut Context<Self>) {
        if self.section != s {
            self.section = s;
            self.refresh_section(cx);
        }
        cx.notify();
    }

    fn cycle_section(&mut self, delta: i32, window: &mut Window, cx: &mut Context<Self>) {
        let i = Section::ALL.iter().position(|s| *s == self.section).unwrap_or(0) as i32;
        let n = Section::ALL.len() as i32;
        let next = Section::ALL[((i + delta).rem_euclid(n)) as usize];
        self.go(next, cx);
        self.focus.focus(window);
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plan.is_some() {
            self.discard_plan(cx);
        } else if self.discover.detail.is_some() {
            self.discover.detail = None;
            self.discover.listing = None;
        } else if self.selected_mod.is_some() {
            self.selected_mod = None;
            self.mod_files = None;
        }
        self.focus.focus(window);
        cx.notify();
    }

    pub fn refresh_section(&mut self, cx: &mut Context<Self>) {
        match self.section {
            Section::Discover => {
                if self.discover.results.is_none() {
                    self.load_discover(cx)
                }
            }
            Section::Mods => self.load_mods(cx),
            Section::Profiles => self.load_profiles(cx),
            Section::Downloads => self.downloads = self.engine.downloads(),
            Section::Frameworks => {
                self.load_frameworks(cx);
                self.load_resolved(cx);
            }
            Section::Setup => self.refresh_setup(cx),
            Section::Settings => self.settings = self.engine.settings(),
            Section::Diagnostics => self.load_diagnostics(cx),
        }
    }

    pub fn refresh_setup(&mut self, cx: &mut Context<Self>) {
        self.run(
            "setup",
            cx,
            |e| {
                let state = e.setup_state();
                let saved = e.saved_emulators();
                let game = e.game_version().ok();
                Ok((state, saved, game))
            },
            |this, (state, saved, game), cx| {
                this.setup = state;
                this.saved_emulators = saved;
                this.game_detection = game;
                if this.setup.emulator.is_some() {
                    this.dirty_library = true;
                    this.dirty_frameworks = true;
                    this.dirty_profiles = true;
                    this.refresh_dirty(cx);
                }
            },
        );
    }

    pub fn load_mods(&mut self, cx: &mut Context<Self>) {
        self.run(
            "mods",
            cx,
            |e| Ok((e.mods()?, e.conflicts().unwrap_or_default())),
            |this, (mods, conflicts), _| {
                this.mods = mods;
                this.conflicts = conflicts;
                if let Some(id) = &this.selected_mod {
                    if !this.mods.iter().any(|m| &m.id == id) {
                        this.selected_mod = None;
                    }
                }
            },
        );
    }

    pub fn load_frameworks(&mut self, cx: &mut Context<Self>) {
        self.run("frameworks", cx, |e| e.framework_status(), |this, f, _| this.frameworks = f);
    }

    pub fn load_resolved(&mut self, cx: &mut Context<Self>) {
        let mode = self.fw_mode;
        let sel: Vec<FrameworkSelection> = self.fw_choice.iter().map(|(k, v)| FrameworkSelection { framework_id: k.clone(), version: v.clone() }).collect();
        let extra = self.fw_extra.clone();
        self.run("resolve", cx, move |e| e.resolve_setup(mode, sel, extra), |this, r, _| this.resolved = Some(r));
    }

    pub fn load_profiles(&mut self, cx: &mut Context<Self>) {
        self.run("profiles", cx, |e| e.profiles(), |this, p, _| this.profiles = p);
    }

    pub fn load_diagnostics(&mut self, cx: &mut Context<Self>) {
        self.run("diagnostics", cx, |e| Ok(e.diagnostics()), |this, d, _| this.diagnostics = Some(d));
    }

    pub fn thumb(&mut self, url: &str, cx: &mut Context<Self>) -> Option<PathBuf> {
        if let Some(p) = self.thumbs.get(url) {
            return Some(p.clone());
        }
        if self.thumb_pending.insert(url.to_string()) {
            let u = url.to_string();
            let engine = self.engine.clone();
            cx.spawn(async move |this, cx| {
                let u2 = u.clone();
                let r = cx.background_executor().spawn(async move { engine.gb_image(&u2) }).await;
                let _ = this.update(cx, |this, cx| {
                    if let Ok(p) = r {
                        this.thumbs.insert(u, PathBuf::from(p));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        None
    }

    // ---------------------------------------------------------------- rendering

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme();
        let mut col = v_flex()
            .w(px(210.))
            .h_full()
            .flex_shrink_0()
            .bg(t.sidebar)
            .border_r_1()
            .border_color(t.sidebar_border)
            .p_3()
            .gap_1()
            .child(
                v_flex()
                    .pb_3()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).text_color(t.sidebar_foreground).child("SUMM"))
                    .child(div().text_xs().text_color(t.muted_foreground).child("Smash Ultimate Mod Manager")),
            );
        for (i, s) in Section::ALL.iter().enumerate() {
            let s = *s;
            let badge = match s {
                Section::Downloads => {
                    let n = self.downloads.iter().filter(|d| !d.state.is_terminal() && d.state != DownloadState::Paused).count();
                    (n > 0).then(|| format!(" ({n})"))
                }
                Section::Mods => {
                    let n = self.mods.iter().filter(|m| m.update_available).count();
                    (n > 0).then(|| format!(" ({n} updates)"))
                }
                _ => None,
            };
            col = col.child(
                Button::new(SharedString::from(format!("nav-{i}")))
                    .ghost()
                    .w_full()
                    .justify_start()
                    .selected(self.section == s)
                    .label(format!("{}{}", s.label(), badge.unwrap_or_default()))
                    .tooltip(format!("Ctrl+{}", i + 1))
                    .on_click(cx.listener(move |this, _, _, cx| this.go(s, cx))),
            );
        }
        let emu = self
            .setup
            .emulator
            .as_ref()
            .map(|e| format!("{} {}", e.display_name, e.version.clone().unwrap_or_default()))
            .unwrap_or_else(|| "No emulator selected".into());
        let game = self.setup.game_version.clone().map(|v| format!("Smash {v}")).unwrap_or_else(|| "Game version unknown".into());
        col.child(div().flex_1()).child(
            v_flex()
                .gap_0p5()
                .text_xs()
                .text_color(t.muted_foreground)
                .child(emu)
                .child(game)
                .when(!self.setup.storage_ok && self.setup.emulator.is_some(), |d| d.child(div().text_color(t.danger).child("SD card not writable"))),
        ).into_any_element()
    }

    fn render_toasts(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme();
        let mut col = v_flex().absolute().bottom_4().right_4().gap_2().w(px(380.));
        for (label, done, total, msg) in self.tasks.values() {
            let pct = if *total > 0 { (*done as f32 / *total as f32 * 100.0).min(100.0) } else { 0.0 };
            col = col.child(
                v_flex()
                    .p_3()
                    .gap_1()
                    .rounded_md()
                    .bg(t.popover)
                    .border_1()
                    .border_color(t.border)
                    .shadow_md()
                    .child(div().text_sm().child(format!("{label} {}", if msg.is_empty() { String::new() } else { format!("— {msg}") })))
                    .child(gpui_component::progress::Progress::new().value(pct)),
            );
        }
        for toast in &self.toasts {
            let (bg, fg) = match toast.level {
                ToastLevel::Info => (t.popover, t.popover_foreground),
                ToastLevel::Success => (t.success, t.success_foreground),
                ToastLevel::Error => (t.danger, t.danger_foreground),
            };
            let id = toast.id;
            col = col.child(
                h_flex()
                    .id(SharedString::from(format!("toast-{id}")))
                    .w_full()
                    .p_3()
                    .gap_2()
                    .rounded_md()
                    .bg(bg)
                    .text_color(fg)
                    .shadow_md()
                    .text_sm()
                    .child(div().flex_1().min_w_0().child(toast.text.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toasts.retain(|t| t.id != id);
                        cx.notify();
                    })),
            );
        }
        col.into_any_element()
    }
}

/// Human-readable error text.
pub fn friendly(e: &SummError) -> String {
    match e {
        SummError::Network(m) => format!("Network problem: {m}"),
        SummError::Http { status: 404, .. } => "Not found on the server.".into(),
        SummError::Http { status, message } => format!("Server error {status}: {message}"),
        other => other.to_string(),
    }
}

pub fn fmt_bytes(b: u64) -> String {
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} B") } else { format!("{v:.1} {}", U[i]) }
}

pub fn fmt_date(ts: i64) -> String {
    if ts <= 0 {
        return "—".into();
    }
    // Civil date from days since epoch (Howard Hinnant's algorithm).
    let days = ts.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}

impl Render for SummApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content: AnyElement = if self.wizard.is_some() {
            self.render_wizard(window, cx).into_any_element()
        } else if self.plan.is_some() {
            self.render_plan(window, cx).into_any_element()
        } else {
            match self.section {
                Section::Discover => self.render_discover(window, cx).into_any_element(),
                Section::Mods => self.render_mods(window, cx).into_any_element(),
                Section::Profiles => self.render_profiles(window, cx).into_any_element(),
                Section::Downloads => self.render_downloads(window, cx).into_any_element(),
                Section::Frameworks => self.render_frameworks(window, cx).into_any_element(),
                Section::Setup => self.render_setup(window, cx).into_any_element(),
                Section::Settings => self.render_settings(window, cx).into_any_element(),
                Section::Diagnostics => self.render_diagnostics(window, cx).into_any_element(),
            }
        };
        let sidebar = self.render_sidebar(cx);
        let toasts = self.render_toasts(cx);
        let t = cx.theme();
        h_flex()
            .key_context("Summ")
            .track_focus(&self.focus)
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .on_action(cx.listener(|this, _: &GoDiscover, _, cx| this.go(Section::Discover, cx)))
            .on_action(cx.listener(|this, _: &GoMods, _, cx| this.go(Section::Mods, cx)))
            .on_action(cx.listener(|this, _: &GoProfiles, _, cx| this.go(Section::Profiles, cx)))
            .on_action(cx.listener(|this, _: &GoDownloads, _, cx| this.go(Section::Downloads, cx)))
            .on_action(cx.listener(|this, _: &GoFrameworks, _, cx| this.go(Section::Frameworks, cx)))
            .on_action(cx.listener(|this, _: &GoSetup, _, cx| this.go(Section::Setup, cx)))
            .on_action(cx.listener(|this, _: &GoSettings, _, cx| this.go(Section::Settings, cx)))
            .on_action(cx.listener(|this, _: &GoDiagnostics, _, cx| this.go(Section::Diagnostics, cx)))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.go(Section::Discover, cx);
                this.search_input.update(cx, |s, cx| s.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| {
                this.discover.results = None;
                this.refresh_section(cx);
            }))
            .on_action(cx.listener(|this, _: &Back, window, cx| this.back(window, cx)))
            .on_action(cx.listener(|this, _: &NextSection, window, cx| this.cycle_section(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevSection, window, cx| this.cycle_section(-1, window, cx)))
            .when(self.wizard.is_none(), |d| d.child(sidebar))
            .child(div().flex_1().h_full().min_w_0().child(content))
            .child(toasts)
    }
}

/// Section header with a title, subtitle and actions.
pub fn header(title: &str, subtitle: Option<String>, actions: Vec<AnyElement>, cx: &App) -> impl IntoElement {
    let t = cx.theme();
    h_flex()
        .w_full()
        .px_6()
        .py_4()
        .gap_3()
        .border_b_1()
        .border_color(t.border)
        .child(
            v_flex()
                .flex_1()
                .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
                .when_some(subtitle, |d, s| d.child(div().text_sm().text_color(t.muted_foreground).child(s))),
        )
        .children(actions)
}

pub fn small_button(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Button {
    Button::new(ElementId::Name(id.into())).small().label(label)
}

pub fn card(cx: &App) -> Div {
    let t = cx.theme();
    v_flex().p_4().gap_2().rounded_lg().border_1().border_color(t.border).bg(t.background)
}

pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
}

pub fn status_color(s: SupportStatus, cx: &App) -> Hsla {
    let t = cx.theme();
    match s {
        SupportStatus::Verified => t.success,
        SupportStatus::ReportedWorking => t.info,
        SupportStatus::Experimental => t.warning,
        SupportStatus::Incompatible => t.danger,
        SupportStatus::Unknown => t.muted_foreground,
    }
}
