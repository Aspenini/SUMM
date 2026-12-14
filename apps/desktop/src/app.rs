//! Application state: navigation, background work, engine events, toasts and shortcuts.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, VecModel};
use summ_engine::summ_core::model::*;
use summ_engine::summ_core::{Result as SResult, SummError};
use summ_engine::{Engine, EventListener, UnmanagedItem};

use crate::gamepad::PadCommand;
use crate::images::Images;
use crate::ui::{Arg, Handler, Sync, Ui, sync_simple};
use crate::{AppWindow, Nav, NavItem, TaskItem, Toast as SToast, Tone};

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
    /// The everyday pages, in sidebar order. Settings sits apart at the bottom of the sidebar.
    pub const MAIN: [Section; 4] = [Section::Discover, Section::Mods, Section::Profiles, Section::Downloads];
    /// The pages grouped under Settings, in tab order.
    pub const SETTINGS: [Section; 4] = [Section::Settings, Section::Setup, Section::Frameworks, Section::Diagnostics];

    pub fn label(self) -> &'static str {
        match self {
            Section::Discover => "Discover",
            Section::Mods => "My Mods",
            Section::Profiles => "Profiles",
            Section::Downloads => "Downloads",
            Section::Settings => "General",
            Section::Setup => "Emulator",
            Section::Frameworks => "Frameworks",
            Section::Diagnostics => "Diagnostics",
        }
    }

    pub fn in_settings(self) -> bool {
        Section::SETTINGS.contains(&self)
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

/// Work finished on another thread, applied on the UI thread.
pub type Job = Box<dyn FnOnce(&mut App) + Send>;

struct Forwarder(Mutex<Sender<EngineEvent>>);

impl EventListener for Forwarder {
    fn on_event(&self, event: EngineEvent) {
        if let Ok(tx) = self.0.lock() {
            let _ = tx.send(event);
        }
        wake();
    }
}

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

/// A pending "are you sure?" question.
pub struct Confirm {
    pub title: String,
    pub message: String,
    pub ok_label: String,
    pub on_ok: Rc<dyn Fn(&mut App)>,
}

pub struct App {
    pub engine: Arc<Engine>,
    window: slint::Weak<AppWindow>,
    jobs_tx: Sender<Job>,
    jobs_rx: Receiver<Job>,
    events: Receiver<EngineEvent>,
    pad: Option<Receiver<PadCommand>>,

    pub section: Section,
    /// The Settings tab shown when Settings is opened again.
    pub settings_tab: Section,
    pub busy: BTreeMap<String, ()>,
    pub tasks: BTreeMap<String, (String, u64, u64, String)>,
    pub toasts: Vec<Toast>,
    next_toast: u64,
    pub confirm: Option<Confirm>,

    pub setup: SetupState,
    pub discovered: Vec<EmulatorInstall>,
    pub saved_emulators: Vec<EmulatorInstall>,
    pub game_detection: Option<GameVersionDetection>,
    pub wizard: Option<WizardState>,

    pub discover: DiscoverState,
    pub images: Images,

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

    /// Text typed into inputs, by key.
    pub inputs: HashMap<String, String>,

    handlers: Vec<Handler>,
    sync: Sync,
    nav_model: Rc<VecModel<NavItem>>,
    toast_model: Rc<VecModel<SToast>>,
    task_model: Rc<VecModel<TaskItem>>,
    clipboard: Option<arboard::Clipboard>,
    dirty: bool,
    dirty_library: bool,
    dirty_frameworks: bool,
    dirty_profiles: bool,
}

thread_local! {
    static APP: RefCell<Option<Rc<RefCell<App>>>> = const { RefCell::new(None) };
    static DEFERRED: RefCell<Vec<Box<dyn FnOnce(&mut App)>>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f` with the application state on the UI thread. Calls made while the state is
/// already borrowed (a callback fired during an update) run right after.
pub fn with_app(f: impl FnOnce(&mut App) + 'static) {
    with_app_dyn(Box::new(f));
}

fn with_app_dyn(f: Box<dyn FnOnce(&mut App)>) {
    let Some(app) = APP.with(|a| a.borrow().clone()) else { return };
    let Ok(mut guard) = app.try_borrow_mut() else {
        DEFERRED.with(|d| d.borrow_mut().push(f));
        slint::Timer::single_shot(Duration::ZERO, || with_app_dyn(Box::new(|_| {})));
        return;
    };
    f(&mut guard);
    loop {
        let next = DEFERRED.with(|d| {
            let mut d = d.borrow_mut();
            if d.is_empty() { None } else { Some(d.remove(0)) }
        });
        match next {
            Some(f) => f(&mut guard),
            None => break,
        }
    }
    if guard.dirty {
        guard.render();
    }
}

/// Asks the UI thread to process finished work now instead of at the next tick.
pub fn wake() {
    let _ = slint::invoke_from_event_loop(|| with_app(|a| a.pump()));
}

impl App {
    pub fn install(engine: Arc<Engine>, pad: Option<Receiver<PadCommand>>, window: &AppWindow) {
        let (etx, erx) = channel();
        engine.set_listener(Arc::new(Forwarder(Mutex::new(etx))));
        let (jobs_tx, jobs_rx) = channel();
        let settings = engine.settings();
        let setup = engine.setup_state();
        let wizard = (!setup.completed).then_some(WizardState { step: 0, mode: SetupMode::Automatic });
        let mut inputs = HashMap::new();
        if let Some(u) = &settings.remote_manifest_url {
            inputs.insert("manifest-url".to_string(), u.clone());
        }
        let images = Images::new(engine.clone(), jobs_tx.clone());
        let app = App {
            section: if setup.completed { Section::Discover } else { Section::Setup },
            settings_tab: Section::Settings,
            window: window.as_weak(),
            jobs_tx,
            jobs_rx,
            events: erx,
            pad,
            busy: BTreeMap::new(),
            tasks: BTreeMap::new(),
            toasts: Vec::new(),
            next_toast: 0,
            confirm: None,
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
            images,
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
            downloads: engine.downloads(),
            frameworks: vec![],
            resolved: None,
            fw_mode: SetupMode::Automatic,
            fw_choice: BTreeMap::new(),
            fw_extra: vec![],
            replace_manual: false,
            settings: settings.clone(),
            diagnostics: None,
            inputs,
            handlers: Vec::new(),
            sync: Sync::new(),
            nav_model: Rc::new(VecModel::default()),
            toast_model: Rc::new(VecModel::default()),
            task_model: Rc::new(VecModel::default()),
            clipboard: None,
            dirty: true,
            dirty_library: true,
            dirty_frameworks: true,
            dirty_profiles: true,
            engine,
        };

        window.set_blocks(app.sync.blocks.clone().into());
        window.set_side(app.sync.side.clone().into());
        window.set_page_actions(app.sync.actions.clone().into());
        window.set_page_tabs(app.sync.tabs.clone().into());
        window.set_footer_left(app.sync.footer_left.clone().into());
        window.set_footer_right(app.sync.footer_right.clone().into());
        window.set_nav(app.nav_model.clone().into());
        window.set_toasts(app.toast_model.clone().into());
        window.set_tasks(app.task_model.clone().into());
        window.invoke_apply_theme(theme_index(settings.theme));

        let ui = window.global::<crate::Ui>();
        ui.on_act(|id| with_app(move |a| a.act(id, Arg::None)));
        ui.on_toggled(|id, v| {
            with_app(move |a| {
                a.sync.note_toggle(id, v);
                a.act(id, Arg::Bool(v));
            })
        });
        ui.on_chose(|id, i| {
            with_app(move |a| {
                a.sync.note_choice(id, i);
                if i >= 0 {
                    a.act(id, Arg::Index(i as usize));
                }
            })
        });
        ui.on_edited(|key, text| {
            with_app(move |a| {
                a.sync.note_edit(&key, &text);
                a.inputs.insert(key.to_string(), text.to_string());
                if key == "mod-filter" {
                    a.dirty = true;
                }
            })
        });
        ui.on_submitted(|key, text| {
            with_app(move |a| {
                a.inputs.insert(key.to_string(), text.to_string());
                a.submitted(&key);
            })
        });
        ui.on_open_link(|url| {
            let _ = summ_engine::open_external(&url);
        });
        ui.on_nav(|i| {
            with_app(move |a| {
                if let Some(s) = Section::MAIN.get(i as usize) {
                    a.go(*s);
                } else {
                    a.go(a.settings_tab);
                }
            })
        });
        ui.on_dismiss_toast(|id| {
            with_app(move |a| {
                a.toasts.retain(|t| t.id as i32 != id);
                a.dirty = true;
            })
        });
        ui.on_shortcut(|name| with_app(move |a| a.shortcut(&name)));

        let app = Rc::new(RefCell::new(app));
        APP.with(|a| *a.borrow_mut() = Some(app));
        with_app(|a| {
            a.refresh_setup();
            a.load_discover();
            a.dirty = true;
        });
    }

    // ---------------------------------------------------------------- background work

    /// Runs `work` on a background thread, then `done` on the UI thread. Errors become toasts.
    pub fn run<T: Send + 'static>(
        &mut self,
        key: &str,
        work: impl FnOnce(&Engine) -> SResult<T> + Send + 'static,
        done: impl FnOnce(&mut App, T) + Send + 'static,
    ) {
        let key = key.to_string();
        self.busy.insert(key.clone(), ());
        self.dirty = true;
        let engine = self.engine.clone();
        let tx = self.jobs_tx.clone();
        let spawned = std::thread::Builder::new().name(format!("summ-{key}")).spawn(move || {
            let r = work(&engine);
            let _ = tx.send(Box::new(move |app: &mut App| {
                app.busy.remove(&key);
                match r {
                    Ok(v) => done(app, v),
                    Err(e) => app.toast(ToastLevel::Error, friendly(&e)),
                }
                app.dirty = true;
            }));
            wake();
        });
        if let Err(e) = spawned {
            self.toast(ToastLevel::Error, format!("could not start background work: {e}"));
        }
    }

    pub fn is_busy(&self, key: &str) -> bool {
        self.busy.contains_key(key)
    }

    pub fn toast(&mut self, level: ToastLevel, text: impl Into<String>) {
        let text = text.into();
        self.dirty = true;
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

    pub fn ask(&mut self, title: impl Into<String>, message: impl Into<String>, ok_label: &str, on_ok: impl Fn(&mut App) + 'static) {
        self.confirm = Some(Confirm { title: title.into(), message: message.into(), ok_label: ok_label.to_string(), on_ok: Rc::new(on_ok) });
        self.dirty = true;
    }

    pub fn copy_text(&mut self, text: String) -> bool {
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        match self.clipboard.as_mut().map(|c| c.set_text(text)) {
            Some(Ok(())) => true,
            Some(Err(e)) => {
                self.toast(ToastLevel::Error, format!("Could not use the clipboard: {e}"));
                false
            }
            None => {
                self.toast(ToastLevel::Error, "The clipboard is not available");
                false
            }
        }
    }

    pub fn input(&self, key: &str) -> String {
        self.inputs.get(key).cloned().unwrap_or_default()
    }

    /// Called every 50 ms and whenever background work finishes.
    pub fn pump(&mut self) {
        while let Ok(job) = self.jobs_rx.try_recv() {
            job(self);
            self.dirty = true;
        }
        while let Ok(e) = self.events.try_recv() {
            self.on_engine_event(e);
            self.dirty = true;
        }
        let pads: Vec<PadCommand> = self.pad.as_ref().map(|p| p.try_iter().collect()).unwrap_or_default();
        for p in pads {
            self.on_pad(p);
        }
        let before = self.toasts.len();
        self.toasts.retain(|t| t.at.elapsed() < Duration::from_secs(if t.level == ToastLevel::Error { 9 } else { 5 }));
        if before != self.toasts.len() {
            self.dirty = true;
        }
        if self.dirty_library || self.dirty_frameworks || self.dirty_profiles {
            self.refresh_dirty();
        }
        if self.dirty {
            self.render();
        }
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

    fn on_pad(&mut self, p: PadCommand) {
        use slint::platform::{Key, WindowEvent};
        let press = |w: &AppWindow, key: Key| {
            let text: slint::SharedString = key.into();
            w.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            w.window().dispatch_event(WindowEvent::KeyReleased { text });
        };
        let Some(w) = self.window.upgrade() else { return };
        match p {
            PadCommand::Prev => press(&w, Key::Backtab),
            PadCommand::Next => press(&w, Key::Tab),
            PadCommand::Up => press(&w, Key::UpArrow),
            PadCommand::Down => press(&w, Key::DownArrow),
            PadCommand::Activate => press(&w, Key::Return),
            PadCommand::Back => self.back(),
            PadCommand::PrevSection => self.cycle_section(-1),
            PadCommand::NextSection => self.cycle_section(1),
            PadCommand::Search => self.shortcut("search"),
            PadCommand::Refresh => self.shortcut("refresh"),
            PadCommand::Menu => self.go(self.settings_tab),
        }
    }

    fn refresh_dirty(&mut self) {
        if self.setup.emulator.is_none() {
            return;
        }
        if std::mem::take(&mut self.dirty_library) {
            self.load_mods();
        }
        if std::mem::take(&mut self.dirty_frameworks) {
            self.load_frameworks();
        }
        if std::mem::take(&mut self.dirty_profiles) {
            self.load_profiles();
        }
    }

    // ---------------------------------------------------------------- input

    fn act(&mut self, id: i32, arg: Arg) {
        if let Some(h) = usize::try_from(id).ok().and_then(|i| self.handlers.get(i)).cloned() {
            h(self, arg);
        }
        self.dirty = true;
    }

    fn submitted(&mut self, key: &str) {
        match key {
            "search" => {
                let q = self.input("search").trim().to_string();
                if q.chars().count() >= 2 {
                    self.discover.query = Some(q);
                    self.discover.category = None;
                    self.discover.detail = None;
                    self.discover.page = 1;
                    self.load_discover();
                } else {
                    self.toast(ToastLevel::Info, "Type at least two characters to search");
                }
            }
            "path" => {
                let p = self.input("path");
                self.use_path(p);
            }
            _ => {}
        }
        self.dirty = true;
    }

    fn shortcut(&mut self, name: &str) {
        if let Some(n) = name.strip_prefix("go:").and_then(|n| n.parse::<usize>().ok()) {
            if self.wizard.is_none() {
                match n {
                    1..=4 => self.go(Section::MAIN[n - 1]),
                    5 => self.go(self.settings_tab),
                    _ => {}
                }
            }
            return;
        }
        match name {
            "emulator" if self.wizard.is_none() => {
                self.plan_close_if_open();
                self.go(Section::Setup);
            }
            "frameworks" if self.wizard.is_none() => {
                self.plan_close_if_open();
                self.go(Section::Frameworks);
            }
            "launch" => self.run("launch", |e| e.launch(None), |a, _| a.toast(ToastLevel::Info, "Starting the emulator")),
            "search" if self.wizard.is_none() => {
                self.plan_close_if_open();
                self.discover.detail = None;
                self.go(Section::Discover);
                if let Some(w) = self.window.upgrade() {
                    w.global::<Nav>().set_search_pending(true);
                }
            }
            "refresh" => {
                self.discover.results = None;
                self.refresh_section();
            }
            "back" => self.back(),
            "next-section" => self.cycle_section(1),
            "prev-section" => self.cycle_section(-1),
            _ => {}
        }
        self.dirty = true;
    }

    fn plan_close_if_open(&mut self) {
        if self.plan.is_some() {
            self.discard_plan();
        }
    }

    // ---------------------------------------------------------------- navigation

    pub fn go(&mut self, s: Section) {
        if s.in_settings() {
            self.settings_tab = s;
        }
        if self.section != s {
            self.section = s;
            self.refresh_section();
        }
        self.dirty = true;
    }

    fn cycle_section(&mut self, delta: i32) {
        if self.wizard.is_some() {
            return;
        }
        // The four main pages, then Settings (on its last tab).
        let i = Section::MAIN.iter().position(|s| *s == self.section).unwrap_or(Section::MAIN.len()) as i32;
        let n = Section::MAIN.len() as i32 + 1;
        let next = (i + delta).rem_euclid(n) as usize;
        self.go(Section::MAIN.get(next).copied().unwrap_or(self.settings_tab));
    }

    fn back(&mut self) {
        if self.confirm.is_some() {
            self.confirm = None;
        } else if self.plan.is_some() {
            self.discard_plan();
        } else if self.discover.detail.is_some() {
            self.discover.detail = None;
            self.discover.listing = None;
        } else if self.selected_mod.is_some() {
            self.selected_mod = None;
            self.mod_files = None;
        }
        self.dirty = true;
    }

    pub fn refresh_section(&mut self) {
        match self.section {
            Section::Discover => {
                if self.discover.results.is_none() {
                    self.load_discover()
                }
            }
            Section::Mods => self.load_mods(),
            Section::Profiles => self.load_profiles(),
            Section::Downloads => self.downloads = self.engine.downloads(),
            Section::Frameworks => {
                self.load_frameworks();
                self.load_resolved();
            }
            Section::Setup => self.refresh_setup(),
            Section::Settings => self.settings = self.engine.settings(),
            Section::Diagnostics => self.load_diagnostics(),
        }
        self.dirty = true;
    }

    pub fn refresh_setup(&mut self) {
        self.run(
            "setup",
            |e| {
                let state = e.setup_state();
                let saved = e.saved_emulators();
                let game = e.game_version().ok();
                Ok((state, saved, game))
            },
            |this, (state, saved, game)| {
                this.setup = state;
                this.saved_emulators = saved;
                this.game_detection = game;
                if this.setup.emulator.is_some() {
                    this.dirty_library = true;
                    this.dirty_frameworks = true;
                    this.dirty_profiles = true;
                    this.refresh_dirty();
                }
            },
        );
    }

    pub fn load_mods(&mut self) {
        self.run(
            "mods",
            |e| Ok((e.mods()?, e.conflicts().unwrap_or_default())),
            |this, (mods, conflicts)| {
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

    pub fn load_frameworks(&mut self) {
        self.run("frameworks", |e| e.framework_status(), |this, f| this.frameworks = f);
    }

    pub fn load_resolved(&mut self) {
        let mode = self.fw_mode;
        let sel: Vec<FrameworkSelection> = self.fw_choice.iter().map(|(k, v)| FrameworkSelection { framework_id: k.clone(), version: v.clone() }).collect();
        let extra = self.fw_extra.clone();
        self.run("resolve", move |e| e.resolve_setup(mode, sel, extra), |this, r| this.resolved = Some(r));
    }

    pub fn load_profiles(&mut self) {
        self.run("profiles", |e| e.profiles(), |this, p| this.profiles = p);
    }

    pub fn load_diagnostics(&mut self) {
        self.run("diagnostics", |e| Ok(e.diagnostics()), |this, d| this.diagnostics = Some(d));
    }

    pub fn apply_theme(&self) {
        if let Some(w) = self.window.upgrade() {
            w.invoke_apply_theme(theme_index(self.settings.theme));
        }
    }

    // ---------------------------------------------------------------- rendering

    pub fn render(&mut self) {
        self.dirty = false;
        let Some(w) = self.window.upgrade() else { return };
        let mut ui = if self.wizard.is_some() {
            self.view_wizard()
        } else if self.plan.is_some() {
            self.view_plan()
        } else {
            match self.section {
                Section::Discover => self.view_discover(),
                Section::Mods => self.view_mods(),
                Section::Profiles => self.view_profiles(),
                Section::Downloads => self.view_downloads(),
                Section::Frameworks => self.view_frameworks(),
                Section::Setup => self.view_setup(),
                Section::Settings => self.view_settings(),
                Section::Diagnostics => self.view_diagnostics(),
            }
        };

        // Confirmation dialog.
        match &self.confirm {
            Some(c) => {
                let on_ok = c.on_ok.clone();
                let ok = ui.on(move |a| {
                    a.confirm = None;
                    on_ok(a);
                });
                let cancel = ui.on(|a| a.confirm = None);
                w.set_confirm_title(c.title.as_str().into());
                w.set_confirm_message(c.message.as_str().into());
                w.set_confirm_ok_label(c.ok_label.as_str().into());
                w.set_confirm_ok_action(ok);
                w.set_confirm_cancel_action(cancel);
                w.set_confirm_shown(true);
            }
            None => w.set_confirm_shown(false),
        }

        if self.wizard.is_none() && self.plan.is_none() && self.section.in_settings() {
            ui.page.title = "Settings".into();
            for s in Section::SETTINGS {
                let b = ui.btn(s.label(), move |a| a.go(s)).selected(self.section == s);
                ui.page.tabs.push(b);
            }
        }
        let fresh = self.sync.apply(&ui.page, &self.images.ready);
        self.handlers = std::mem::take(&mut ui.handlers);
        let page = &ui.page;
        w.set_page_id(page.id.as_str().into());
        w.set_page_title(page.title.as_str().into());
        w.set_page_subtitle(page.subtitle.as_str().into());
        match &page.header_input {
            Some((key, placeholder, value)) => {
                w.set_header_input_key(key.as_str().into());
                w.set_header_input_placeholder(placeholder.as_str().into());
                w.set_header_input_value(value.as_str().into());
            }
            None => w.set_header_input_key("".into()),
        }
        w.set_has_side(!page.side.is_empty());
        w.set_content_max_width(page.max_width);
        w.set_show_sidebar(self.wizard.is_none());

        sync_simple(&self.nav_model, self.nav_items());
        w.set_settings_nav(NavItem {
            label: "Settings".into(),
            selected: self.section.in_settings() && self.plan.is_none(),
            hint: "Ctrl+5".into(),
        });
        let (s1, s2, s3) = self.status_lines();
        w.set_status_1(s1.into());
        w.set_status_2(s2.into());
        w.set_status_3(s3.into());
        w.set_can_launch(self.setup.emulator.as_ref().and_then(|e| e.executable.as_ref()).is_some());

        let tasks: Vec<TaskItem> = self
            .tasks
            .values()
            .map(|(label, done, total, msg)| TaskItem {
                label: if msg.is_empty() { label.as_str().into() } else { format!("{label} — {msg}").into() },
                progress: if *total > 0 { (*done as f32 / *total as f32).min(1.0) } else { -1.0 },
            })
            .collect();
        sync_simple(&self.task_model, tasks);
        let toasts: Vec<SToast> = self
            .toasts
            .iter()
            .map(|t| SToast {
                id: t.id as i32,
                text: t.text.as_str().into(),
                tone: match t.level {
                    ToastLevel::Info => Tone::Normal,
                    ToastLevel::Success => Tone::Success,
                    ToastLevel::Error => Tone::Danger,
                },
            })
            .collect();
        sync_simple(&self.toast_model, toasts);

        if fresh {
            w.invoke_page_changed();
        }
    }

    fn nav_items(&self) -> Vec<NavItem> {
        Section::MAIN
            .iter()
            .enumerate()
            .map(|(i, s)| {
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
                NavItem {
                    label: format!("{}{}", s.label(), badge.unwrap_or_default()).into(),
                    selected: self.section == *s && self.plan.is_none(),
                    hint: format!("Ctrl+{}", i + 1).into(),
                }
            })
            .collect()
    }

    fn status_lines(&self) -> (String, String, String) {
        let emu = self
            .setup
            .emulator
            .as_ref()
            .map(|e| format!("{} {}", e.display_name, e.version.clone().unwrap_or_default()))
            .unwrap_or_else(|| "No emulator selected".into());
        let game = self.setup.game_version.clone().map(|v| format!("Smash {v}")).unwrap_or_else(|| "Game version unknown".into());
        // The one problem most worth knowing about, first.
        let warn = if self.setup.emulator.is_none() {
            String::new()
        } else if !self.setup.storage_ok {
            "SD card not writable".to_string()
        } else if self.frameworks.iter().any(|f| f.framework_id == "arcropolis" && f.state == InstalledState::NotInstalled) {
            "ARCropolis not installed".to_string()
        } else {
            String::new()
        };
        (emu, game, warn)
    }

    /// The standard page for sections that need an emulator first.
    pub fn needs_emulator(&self, id: &str, title: &str) -> Option<Ui> {
        if self.setup.emulator.is_some() {
            return None;
        }
        let mut ui = Ui::new(id, title);
        ui.muted("Choose your emulator first (Settings › Emulator).");
        let b = ui.btn("Set up emulator", |a| a.go(Section::Setup)).primary();
        ui.buttons(vec![b]);
        Some(ui)
    }
}

pub fn theme_index(t: ThemeMode) -> i32 {
    match t {
        // The desktop app does not follow the system scheme; a saved "System" shows dark.
        ThemeMode::System => 2,
        ThemeMode::Light => 1,
        ThemeMode::Dark => 2,
        ThemeMode::Oled => 3,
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

pub fn status_tone(s: SupportStatus) -> Tone {
    match s {
        SupportStatus::Verified => Tone::Success,
        SupportStatus::ReportedWorking => Tone::Info,
        SupportStatus::Experimental => Tone::Warning,
        SupportStatus::Incompatible => Tone::Danger,
        SupportStatus::Unknown => Tone::Muted,
    }
}
