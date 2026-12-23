//! Page building and syncing to the Slint window.
//!
//! Views describe a page as a flat list of blocks (`B`) with closures for their actions, much
//! like an immediate-mode UI. After every change the page is rebuilt and compared with what
//! the window shows; only rows that differ are updated, so focus and scroll positions survive.

use std::collections::HashMap;
use std::rc::Rc;

use slint::{Image, Model, ModelRc, SharedString, StyledText, VecModel};

use crate::app::App;
use crate::{Block, Btn, Kind, Line, Tile, Tone};

pub enum Arg {
    None,
    Bool(bool),
    Index(usize),
}

pub type Handler = Rc<dyn Fn(&mut App, Arg)>;

// ------------------------------------------------------------------ data

#[derive(Clone, PartialEq, Debug)]
pub struct Bt {
    pub label: String,
    pub action: i32,
    pub primary: bool,
    pub selected: bool,
    pub enabled: bool,
    pub plain: bool,
}

impl Bt {
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }
    pub fn selected(mut self, s: bool) -> Self {
        self.selected = s;
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    /// A text label in a button row.
    pub fn label(text: impl Into<String>) -> Self {
        Bt { label: text.into(), action: -1, primary: false, selected: false, enabled: true, plain: true }
    }
    fn to_slint(&self) -> Btn {
        Btn {
            label: self.label.as_str().into(),
            action: self.action,
            primary: self.primary,
            selected: self.selected,
            enabled: self.enabled,
            plain: self.plain,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Ln {
    pub text: String,
    pub tone: Tone,
    pub mono: bool,
    pub strong: bool,
}

pub fn ln(text: impl Into<String>, tone: Tone) -> Ln {
    Ln { text: text.into(), tone, mono: false, strong: false }
}

pub fn muted(text: impl Into<String>) -> Ln {
    ln(text, Tone::Muted)
}

#[derive(Clone, PartialEq, Debug)]
pub struct Tl {
    pub title: String,
    pub lines: Vec<Ln>,
    /// URL of a loaded image.
    pub image: Option<String>,
    pub placeholder: String,
    pub action: i32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct B {
    pub kind: Kind,
    pub text: String,
    pub tone: Tone,
    pub size: i32,
    pub title: String,
    pub lines: Vec<Ln>,
    pub badge: String,
    pub badge_tone: Tone,
    pub border_tone: Tone,
    pub actions: Vec<Bt>,
    pub buttons: Vec<Bt>,
    pub click: i32,
    pub switch_shown: bool,
    pub switch_on: bool,
    pub action: i32,
    pub progress: f32,
    pub key: String,
    pub placeholder: String,
    pub value: String,
    pub options: Vec<String>,
    pub selected: i32,
    pub checked: bool,
    /// URLs of loaded images.
    pub images: Vec<String>,
    pub rich: String,
    pub tiles: Vec<Tl>,
}

impl Default for B {
    fn default() -> Self {
        B {
            kind: Kind::Text,
            text: String::new(),
            tone: Tone::Normal,
            size: 0,
            title: String::new(),
            lines: vec![],
            badge: String::new(),
            badge_tone: Tone::Normal,
            border_tone: Tone::Normal,
            actions: vec![],
            buttons: vec![],
            click: -1,
            switch_shown: false,
            switch_on: false,
            action: -1,
            progress: -1.0,
            key: String::new(),
            placeholder: String::new(),
            value: String::new(),
            options: vec![],
            selected: -1,
            checked: false,
            images: vec![],
            rich: String::new(),
            tiles: vec![],
        }
    }
}

impl B {
    /// The part of a row that the widget itself changes (text typed, switch flipped, item chosen).
    /// When Rust wants a different value there, the row is recreated, since Slint widgets stop
    /// following their binding once the user has changed them.
    fn widget_state_differs(&self, other: &B) -> bool {
        self.kind != other.kind
            || self.key != other.key
            || self.value != other.value
            || self.checked != other.checked
            || self.switch_on != other.switch_on
            || self.switch_shown != other.switch_shown
            || self.selected != other.selected
            || self.options != other.options
    }

    fn to_slint(&self, images: &HashMap<String, Image>) -> Block {
        let lines = |l: &[Ln]| -> ModelRc<Line> {
            ModelRc::new(VecModel::from(
                l.iter().map(|l| Line { text: l.text.as_str().into(), tone: l.tone, mono: l.mono, strong: l.strong }).collect::<Vec<_>>(),
            ))
        };
        let btns = |b: &[Bt]| -> ModelRc<Btn> { ModelRc::new(VecModel::from(b.iter().map(Bt::to_slint).collect::<Vec<_>>())) };
        let rich = if self.kind == Kind::Rich {
            StyledText::from_markdown(&self.rich).unwrap_or_else(|_| StyledText::from_plain_text(&self.text))
        } else {
            StyledText::default()
        };
        Block {
            kind: self.kind,
            text: self.text.as_str().into(),
            tone: self.tone,
            size: self.size,
            title: self.title.as_str().into(),
            lines: lines(&self.lines),
            badge: self.badge.as_str().into(),
            badge_tone: self.badge_tone,
            border_tone: self.border_tone,
            actions: btns(&self.actions),
            buttons: btns(&self.buttons),
            click: self.click,
            switch_shown: self.switch_shown,
            switch_on: self.switch_on,
            action: self.action,
            progress: self.progress,
            key: self.key.as_str().into(),
            placeholder: self.placeholder.as_str().into(),
            value: self.value.as_str().into(),
            options: ModelRc::new(VecModel::from(self.options.iter().map(|o| SharedString::from(o.as_str())).collect::<Vec<_>>())),
            selected: self.selected,
            checked: self.checked,
            images: ModelRc::new(VecModel::from(self.images.iter().filter_map(|u| images.get(u).cloned()).collect::<Vec<_>>())),
            rich,
            tiles: ModelRc::new(VecModel::from(
                self.tiles
                    .iter()
                    .map(|t| {
                        let image = t.image.as_ref().and_then(|u| images.get(u).cloned());
                        Tile {
                            title: t.title.as_str().into(),
                            lines: lines(&t.lines),
                            has_image: image.is_some(),
                            image: image.unwrap_or_default(),
                            placeholder: t.placeholder.as_str().into(),
                            action: t.action,
                        }
                    })
                    .collect::<Vec<_>>(),
            )),
        }
    }
}

/// A card (or a frameless row) under construction.
pub struct Card(pub B);

impl Card {
    pub fn new(title: impl Into<String>) -> Self {
        Card(B { kind: Kind::Card, title: title.into(), ..Default::default() })
    }
    /// A row without a frame, for settings and lists inside a section.
    pub fn row(title: impl Into<String>) -> Self {
        Card(B { kind: Kind::Row, title: title.into(), ..Default::default() })
    }
    pub fn line(mut self, l: Ln) -> Self {
        if !l.text.is_empty() {
            self.0.lines.push(l);
        }
        self
    }
    pub fn muted(self, text: impl Into<String>) -> Self {
        self.line(muted(text))
    }
    pub fn tone(self, text: impl Into<String>, tone: Tone) -> Self {
        self.line(ln(text, tone))
    }
    pub fn badge(mut self, text: impl Into<String>, tone: Tone) -> Self {
        self.0.badge = text.into();
        self.0.badge_tone = tone;
        self
    }
    pub fn border(mut self, tone: Tone) -> Self {
        self.0.border_tone = tone;
        self
    }
    pub fn border_if(self, cond: bool, tone: Tone) -> Self {
        if cond { self.border(tone) } else { self }
    }
    pub fn big(mut self) -> Self {
        self.0.size = 2;
        self
    }
    /// A button on the right of the title.
    pub fn action(mut self, b: Bt) -> Self {
        self.0.actions.push(b);
        self
    }
    /// A button in the wrapping row below the text.
    pub fn button(mut self, b: Bt) -> Self {
        self.0.buttons.push(b);
        self
    }
    pub fn click(mut self, id: i32) -> Self {
        self.0.click = id;
        self
    }
    pub fn switch(mut self, on: bool, id: i32) -> Self {
        self.0.switch_shown = true;
        self.0.switch_on = on;
        self.0.action = id;
        self
    }
    pub fn progress(mut self, p: f32) -> Self {
        self.0.progress = p.clamp(0.0, 1.0);
        self
    }
}

/// Escapes text for CommonMark.
pub fn md_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(
            c,
            '\\' | '`' | '*' | '_' | '{' | '}' | '[' | ']' | '(' | ')' | '#' | '+' | '-' | '.' | '!' | '|' | '<' | '>' | '~' | '&' | '"' | '='
        ) {
            out.push('\\');
        }
        if c == '\n' {
            out.push_str("  \n");
        } else {
            out.push(c);
        }
    }
    out
}

// ------------------------------------------------------------------ builder

#[derive(Default)]
pub struct Page {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub actions: Vec<Bt>,
    /// Tabs under the page title (the Settings pages).
    pub tabs: Vec<Bt>,
    pub header_input: Option<(String, String, String)>,
    pub blocks: Vec<B>,
    pub side: Vec<B>,
    pub footer_left: Vec<Bt>,
    pub footer_right: Vec<Bt>,
    pub max_width: f32,
}

/// Collects a page and the handlers its controls call.
pub struct Ui {
    pub page: Page,
    pub handlers: Vec<Handler>,
    to_side: bool,
}

impl Ui {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Ui { page: Page { id: id.into(), title: title.into(), ..Default::default() }, handlers: Vec::new(), to_side: false }
    }

    pub fn subtitle(&mut self, s: impl Into<String>) {
        self.page.subtitle = s.into();
    }

    /// Following blocks go into the side panel.
    pub fn side(&mut self) {
        self.to_side = true;
    }

    pub fn on(&mut self, f: impl Fn(&mut App) + 'static) -> i32 {
        self.handlers.push(Rc::new(move |a, _| f(a)));
        (self.handlers.len() - 1) as i32
    }

    pub fn on_bool(&mut self, f: impl Fn(&mut App, bool) + 'static) -> i32 {
        self.handlers.push(Rc::new(move |a, arg| {
            if let Arg::Bool(b) = arg {
                f(a, b)
            }
        }));
        (self.handlers.len() - 1) as i32
    }

    pub fn on_index(&mut self, f: impl Fn(&mut App, usize) + 'static) -> i32 {
        self.handlers.push(Rc::new(move |a, arg| {
            if let Arg::Index(i) = arg {
                f(a, i)
            }
        }));
        (self.handlers.len() - 1) as i32
    }

    pub fn btn(&mut self, label: impl Into<String>, f: impl Fn(&mut App) + 'static) -> Bt {
        let action = self.on(f);
        Bt { label: label.into(), action, primary: false, selected: false, enabled: true, plain: false }
    }

    pub fn header_action(&mut self, b: Bt) {
        self.page.actions.push(b);
    }

    pub fn push(&mut self, b: B) {
        if self.to_side { self.page.side.push(b) } else { self.page.blocks.push(b) }
    }

    pub fn card(&mut self, c: Card) {
        self.push(c.0);
    }

    pub fn heading(&mut self, t: impl Into<String>) {
        self.push(B { kind: Kind::Heading, text: t.into(), ..Default::default() });
    }

    pub fn title(&mut self, t: impl Into<String>) {
        self.push(B { kind: Kind::Heading, text: t.into(), size: 2, ..Default::default() });
    }

    pub fn text(&mut self, t: impl Into<String>, tone: Tone) {
        let text = t.into();
        if !text.is_empty() {
            self.push(B { kind: Kind::Text, text, tone, ..Default::default() });
        }
    }

    pub fn muted(&mut self, t: impl Into<String>) {
        self.text(t, Tone::Muted);
    }

    pub fn buttons(&mut self, buttons: Vec<Bt>) {
        if !buttons.is_empty() {
            self.push(B { kind: Kind::Buttons, buttons, ..Default::default() });
        }
    }

    pub fn input(&mut self, key: &str, label: &str, placeholder: &str, value: &str, actions: Vec<Bt>) {
        self.push(B {
            kind: Kind::Input,
            key: key.into(),
            title: label.into(),
            placeholder: placeholder.into(),
            value: value.into(),
            actions,
            ..Default::default()
        });
    }

    pub fn multiline(&mut self, key: &str, placeholder: &str, value: &str) {
        self.push(B { kind: Kind::Multiline, key: key.into(), placeholder: placeholder.into(), value: value.into(), ..Default::default() });
    }

    pub fn choice(&mut self, label: &str, options: Vec<String>, selected: Option<usize>, f: impl Fn(&mut App, usize) + 'static) {
        let action = self.on_index(f);
        self.push(B {
            kind: Kind::Choice,
            title: label.into(),
            options,
            selected: selected.map(|s| s as i32).unwrap_or(-1),
            action,
            ..Default::default()
        });
    }

    pub fn check(&mut self, label: &str, checked: bool, f: impl Fn(&mut App, bool) + 'static) {
        let action = self.on_bool(f);
        self.push(B { kind: Kind::Check, text: label.into(), checked, action, ..Default::default() });
    }

    /// A strip of screenshots (`large = false`) or one description image.
    pub fn images(&mut self, urls: Vec<String>, large: bool) {
        if !urls.is_empty() {
            self.push(B { kind: Kind::Images, images: urls, size: large as i32, ..Default::default() });
        }
    }

    /// Markdown text, with its plain form as a fallback. `size`: 0 body, 1-3 heading levels.
    pub fn rich(&mut self, markdown: String, plain: String, size: i32, tone: Tone) {
        self.push(B { kind: Kind::Rich, rich: markdown, text: plain, size, tone, ..Default::default() });
    }

    pub fn tiles(&mut self, tiles: Vec<Tl>) {
        if !tiles.is_empty() {
            self.push(B { kind: Kind::Tiles, tiles, ..Default::default() });
        }
    }

    pub fn mono(&mut self, text: impl Into<String>, tone: Tone) {
        self.push(B { kind: Kind::Mono, text: text.into(), tone, ..Default::default() });
    }

    pub fn divider(&mut self) {
        self.push(B { kind: Kind::Divider, ..Default::default() });
    }

    /// The attribution that Slint's Royalty-free License requires.
    pub fn about_slint(&mut self) {
        self.push(B { kind: Kind::AboutSlint, ..Default::default() });
    }
}

// ------------------------------------------------------------------ syncing

/// Window-side models and what they currently show.
pub struct Sync {
    pub blocks: Rc<VecModel<Block>>,
    pub side: Rc<VecModel<Block>>,
    pub actions: Rc<VecModel<Btn>>,
    pub tabs: Rc<VecModel<Btn>>,
    pub footer_left: Rc<VecModel<Btn>>,
    pub footer_right: Rc<VecModel<Btn>>,
    pub shown_blocks: Vec<B>,
    pub shown_side: Vec<B>,
    pub page_id: String,
}

impl Sync {
    pub fn new() -> Self {
        Sync {
            blocks: Rc::new(VecModel::default()),
            side: Rc::new(VecModel::default()),
            actions: Rc::new(VecModel::default()),
            tabs: Rc::new(VecModel::default()),
            footer_left: Rc::new(VecModel::default()),
            footer_right: Rc::new(VecModel::default()),
            shown_blocks: vec![],
            shown_side: vec![],
            page_id: String::new(),
        }
    }

    /// Records a value the user typed, so the next sync does not treat it as a change.
    pub fn note_edit(&mut self, key: &str, text: &str) {
        for b in self.shown_blocks.iter_mut().chain(self.shown_side.iter_mut()) {
            if b.key == key {
                b.value = text.to_string();
            }
        }
    }

    pub fn note_toggle(&mut self, action: i32, value: bool) {
        for b in self.shown_blocks.iter_mut().chain(self.shown_side.iter_mut()) {
            if b.action == action {
                if b.switch_shown {
                    b.switch_on = value;
                }
                if b.kind == Kind::Check {
                    b.checked = value;
                }
            }
        }
    }

    pub fn note_choice(&mut self, action: i32, index: i32) {
        for b in self.shown_blocks.iter_mut().chain(self.shown_side.iter_mut()) {
            if b.action == action && b.kind == Kind::Choice {
                b.selected = index;
            }
        }
    }

    /// Returns true when the page changed identity.
    pub fn apply(&mut self, page: &Page, images: &HashMap<String, Image>) -> bool {
        let fresh = page.id != self.page_id;
        if fresh {
            self.page_id = page.id.clone();
            self.blocks.set_vec(page.blocks.iter().map(|b| b.to_slint(images)).collect::<Vec<_>>());
            self.side.set_vec(page.side.iter().map(|b| b.to_slint(images)).collect::<Vec<_>>());
            self.shown_blocks = page.blocks.clone();
            self.shown_side = page.side.clone();
        } else {
            sync_blocks(&self.blocks, &mut self.shown_blocks, &page.blocks, images);
            sync_blocks(&self.side, &mut self.shown_side, &page.side, images);
        }
        sync_simple(&self.actions, page.actions.iter().map(Bt::to_slint).collect());
        sync_simple(&self.tabs, page.tabs.iter().map(Bt::to_slint).collect());
        sync_simple(&self.footer_left, page.footer_left.iter().map(Bt::to_slint).collect());
        sync_simple(&self.footer_right, page.footer_right.iter().map(Bt::to_slint).collect());
        fresh
    }
}

fn sync_blocks(model: &VecModel<Block>, shown: &mut Vec<B>, new: &[B], images: &HashMap<String, Image>) {
    for (i, b) in new.iter().enumerate() {
        if i < shown.len() {
            if &shown[i] != b {
                if shown[i].widget_state_differs(b) {
                    model.remove(i);
                    model.insert(i, b.to_slint(images));
                } else {
                    model.set_row_data(i, b.to_slint(images));
                }
            }
        } else {
            model.push(b.to_slint(images));
        }
    }
    while model.row_count() > new.len() {
        model.remove(model.row_count() - 1);
    }
    *shown = new.to_vec();
}

/// Updates a model of plain values in place.
pub fn sync_simple<T: Clone + PartialEq + 'static>(model: &VecModel<T>, new: Vec<T>) {
    for (i, v) in new.iter().enumerate() {
        if i < model.row_count() {
            if model.row_data(i).as_ref() != Some(v) {
                model.set_row_data(i, v.clone());
            }
        } else {
            model.push(v.clone());
        }
    }
    while model.row_count() > new.len() {
        model.remove(model.row_count() - 1);
    }
}
