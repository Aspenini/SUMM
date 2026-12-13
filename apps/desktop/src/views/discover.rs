//! Discover: GameBanana feeds, search, categories and submission pages.

use summ_engine::summ_core::model::*;

use crate::Tone;
use crate::app::{App, ToastLevel, fmt_bytes, fmt_date};
use crate::ui::{Bt, Card, Tl, Ui, md_escape, muted};

const FEEDS: [(GbFeed, &str); 7] = [
    (GbFeed::Featured, "Featured"),
    (GbFeed::Trending, "Trending"),
    (GbFeed::Latest, "Latest"),
    (GbFeed::Updated, "Updated"),
    (GbFeed::Popular, "Most downloaded"),
    (GbFeed::MostLiked, "Most liked"),
    (GbFeed::MostViewed, "Most viewed"),
];

/// Converts sanitized description spans to CommonMark for Slint's StyledText.
fn spans_markdown(spans: &[RichSpan]) -> (String, String) {
    let mut md = String::new();
    let mut plain = String::new();
    for s in spans {
        plain.push_str(&s.text);
        // Emphasis markers must touch the text, so keep surrounding spaces outside them.
        let core = s.text.trim();
        let lead = &s.text[..s.text.len() - s.text.trim_start().len()];
        let trail = &s.text[s.text.trim_end().len()..];
        if core.is_empty() {
            md.push_str(&md_escape(&s.text));
            continue;
        }
        let mut t = if s.code && !core.contains('`') { format!("`{core}`") } else { md_escape(core) };
        if s.bold {
            t = format!("**{t}**");
        }
        if s.italic {
            t = format!("*{t}*");
        }
        if s.strike {
            t = format!("~~{t}~~");
        }
        if s.underline && s.link.is_none() {
            t = format!("<u>{t}</u>");
        }
        if let Some(url) = &s.link {
            if url.starts_with("https://") || url.starts_with("http://") {
                t = format!("[{t}](<{}>)", url.replace(['<', '>', ' '], ""));
            }
        }
        md.push_str(&md_escape(lead));
        md.push_str(&t);
        md.push_str(&md_escape(trail));
    }
    (md, plain)
}

impl App {
    pub fn load_discover(&mut self) {
        let feed = self.discover.feed;
        let page = self.discover.page;
        let query = self.discover.query.clone();
        let cat = self.discover.category.as_ref().map(|c| c.id);
        self.run(
            "discover",
            move |e| match (query, cat) {
                (Some(q), _) => e.gb_search(&q, page),
                (None, Some(c)) => e.gb_category(c, summ_engine::IndexSort::Updated, page),
                (None, None) => e.gb_feed(feed, page),
            },
            |this, p| this.discover.results = Some(p),
        );
        if self.discover.categories.is_empty() {
            self.run("categories", |e| e.gb_categories(), |this, c| this.discover.categories = c);
        }
    }

    pub fn open_mod(&mut self, id: u64) {
        self.discover.listing = None;
        self.run("mod-detail", move |e| e.gb_mod(id), |this, d| this.discover.detail = Some(d));
    }

    pub fn download_file(&mut self, mod_id: u64, file_id: u64) {
        self.run(
            "download",
            move |e| e.download_gb_file(mod_id, file_id),
            |this, d| {
                this.toast(ToastLevel::Info, format!("Downloading {}", d.file_name));
                if !this.downloads.iter().any(|x| x.id == d.id) {
                    this.downloads.insert(0, d);
                }
            },
        );
    }

    pub fn view_discover(&mut self) -> Ui {
        if self.discover.detail.is_some() {
            return self.view_mod_detail();
        }
        let d = &self.discover;
        let title = match (&d.query, &d.category) {
            (Some(q), _) => format!("Search: {q}"),
            (None, Some(c)) => format!("Category: {}", c.name),
            _ => "Discover".to_string(),
        };
        let id = format!("discover:{:?}:{:?}:{:?}:{}", d.feed, d.category.as_ref().map(|c| c.id), d.query, d.page);
        let mut ui = Ui::new(id, title);
        ui.subtitle(match self.settings.mature_filter {
            MatureFilter::Hide => "Content GameBanana marks as mature is hidden (Settings).",
            MatureFilter::Blur => "Mature content is shown with hidden previews.",
            MatureFilter::Show => "Mature content is shown.",
        });
        ui.page.header_input = Some(("search".into(), "Search GameBanana (Enter)".into(), self.input("search")));
        let refresh = ui.btn("Refresh", |a| {
            a.discover.results = None;
            a.load_discover();
        });
        ui.header_action(refresh);

        let mut feeds = Vec::new();
        for (f, label) in FEEDS {
            let selected = self.discover.query.is_none() && self.discover.category.is_none() && self.discover.feed == f;
            feeds.push(
                ui.btn(label, move |a| {
                    a.discover.feed = f;
                    a.discover.query = None;
                    a.discover.category = None;
                    a.discover.page = 1;
                    a.load_discover();
                })
                .selected(selected),
            );
        }
        ui.buttons(feeds);

        if !self.discover.categories.is_empty() {
            let cats = self.discover.categories.clone();
            let mut options = vec!["All categories".to_string()];
            options.extend(cats.iter().map(|c| format!("{} ({})", c.name, c.item_count)));
            let selected = self.discover.category.as_ref().and_then(|c| cats.iter().position(|x| x.id == c.id)).map(|i| i + 1).unwrap_or(0);
            ui.choice("Category", options, Some(selected), move |a, i| {
                a.discover.query = None;
                a.discover.page = 1;
                a.discover.category = i.checked_sub(1).and_then(|i| cats.get(i).cloned());
                a.load_discover();
            });
        }

        let results = self.discover.results.clone();
        let loading = self.is_busy("discover");
        if loading && results.is_none() {
            ui.muted("Loading…");
        }
        if results.as_ref().is_some_and(|p| p.items.is_empty()) {
            ui.muted("Nothing to show here.");
        }
        if let Some(p) = &results {
            let mut tiles = Vec::new();
            for m in &p.items {
                let hidden = m.visibility != ContentVisibility::Show && self.settings.mature_filter != MatureFilter::Show && !self.discover.revealed.contains(&m.id);
                let image = if hidden { None } else { m.thumbnail_url.as_deref().and_then(|u| self.images.get(u)) };
                let id = m.id;
                let action = ui.on(move |a| a.open_mod(id));
                let stats = format!(
                    "♥ {}{}{}",
                    m.likes,
                    if m.downloads > 0 { format!(" · ⬇ {}", m.downloads) } else { String::new() },
                    if m.date_updated > 0 { format!(" · {}", fmt_date(m.date_updated)) } else { String::new() }
                );
                let category = [m.root_category.clone(), m.sub_category.clone()].into_iter().flatten().collect::<Vec<_>>().join(" › ");
                let mut lines = vec![muted(format!("by {}", m.submitter))];
                if !category.is_empty() {
                    lines.push(muted(category));
                }
                lines.push(muted(stats));
                if m.is_obsolete {
                    lines.push(crate::ui::ln("Marked obsolete by its author", Tone::Warning));
                }
                tiles.push(Tl {
                    title: m.name.clone(),
                    lines,
                    image,
                    placeholder: if hidden { "Content warning — open to view".into() } else { String::new() },
                    action,
                });
            }
            ui.tiles(tiles);
        }

        let page = self.discover.page;
        let has_more = results.as_ref().is_some_and(|p| !p.is_complete && !p.items.is_empty());
        let prev = ui
            .btn("Previous", |a| {
                a.discover.page = a.discover.page.saturating_sub(1).max(1);
                a.load_discover();
            })
            .enabled(page > 1 && !loading);
        let next = ui
            .btn("Next", |a| {
                a.discover.page += 1;
                a.load_discover();
            })
            .enabled(has_more && !loading);
        ui.buttons(vec![prev, Bt::label(format!("Page {page}")), next]);
        ui
    }

    fn view_mod_detail(&mut self) -> Ui {
        let d = self.discover.detail.clone().expect("detail");
        let mod_id = d.summary.id;
        let warn = d.summary.visibility != ContentVisibility::Show;
        let revealed = !warn || self.settings.mature_filter == MatureFilter::Show || self.discover.revealed.contains(&mod_id);
        let installed = self.mods.iter().find(|m| m.gb_mod_id == Some(mod_id)).cloned();

        let mut ui = Ui::new(format!("mod:{mod_id}"), d.summary.name.clone());
        ui.subtitle(format!(
            "by {} · {} · updated {}{}",
            d.summary.submitter,
            [d.summary.root_category.clone(), d.summary.sub_category.clone()].into_iter().flatten().collect::<Vec<_>>().join(" › "),
            fmt_date(d.summary.date_updated),
            d.summary.version.as_ref().map(|v| format!(" · version {v}")).unwrap_or_default()
        ));
        let back = ui.btn("Back", |a| {
            a.discover.detail = None;
            a.discover.listing = None;
        });
        ui.header_action(back);
        let url = d.summary.profile_url.clone();
        let open = ui.btn("Open on GameBanana", move |_| {
            let _ = summ_engine::open_external(&url);
        });
        ui.header_action(open);

        if warn && !revealed {
            let show = ui.btn("Show previews", move |a| {
                a.discover.revealed.insert(mod_id);
            });
            ui.card(Card::new("GameBanana shows a content warning for this submission.").border(Tone::Warning).action(show));
        }
        if let Some(m) = installed {
            ui.card(Card::new(format!(
                "Installed{}{}",
                m.version.map(|v| format!(" (version {v})")).unwrap_or_default(),
                if m.update_available { " — an update is available" } else { "" }
            )));
        }
        if revealed {
            let shots: Vec<String> = d.screenshots.iter().take(6).filter_map(|u| self.images.get(u)).collect();
            ui.images(shots, false);
        }

        ui.heading("Files");
        if d.is_withheld || d.is_trashed {
            ui.text("This submission is withheld or trashed on GameBanana and cannot be downloaded.", Tone::Danger);
        }
        for f in d.files.iter().chain(d.archived_files.iter()) {
            let file_id = f.id;
            let flagged = f.antivirus_result.as_deref().is_some_and(|a| !a.eq_ignore_ascii_case("clean") && !a.is_empty());
            let listing_open = self.discover.listing.as_ref().map(|(id, _)| *id) == Some(file_id);
            let contents = ui.btn(if listing_open { "Hide contents" } else { "Contents" }, move |a| {
                if a.discover.listing.as_ref().map(|(id, _)| *id) == Some(file_id) {
                    a.discover.listing = None;
                } else {
                    a.run("listing", move |e| e.gb_file_listing(file_id), move |a, l| a.discover.listing = Some((file_id, l)));
                }
            });
            let download = ui.btn("Download", move |a| a.download_file(mod_id, file_id)).primary().enabled(!(flagged || d.is_withheld || d.is_trashed));
            let mut card = Card::new(f.file_name.clone())
                .muted(format!(
                    "{} · added {} · {} downloads{}{}",
                    fmt_bytes(f.size),
                    fmt_date(f.date_added),
                    f.download_count,
                    f.version.as_ref().map(|v| format!(" · version {v}")).unwrap_or_default(),
                    if f.is_archived { " · archived" } else { "" }
                ))
                .muted(f.description.clone().unwrap_or_default())
                .action(contents)
                .action(download);
            if flagged {
                card = card.tone("Flagged by GameBanana's antivirus scan — download blocked.", Tone::Danger);
            }
            ui.card(card);
            if listing_open {
                let lines = self.discover.listing.as_ref().map(|(_, l)| l.clone()).unwrap_or_default();
                let mut text = lines.iter().take(2000).cloned().collect::<Vec<_>>().join("\n");
                if lines.len() > 2000 {
                    text.push_str(&format!("\n… and {} more", lines.len() - 2000));
                }
                ui.mono(if text.is_empty() { "(empty archive)".to_string() } else { text }, Tone::Normal);
            }
        }
        if d.files.is_empty() && d.archived_files.is_empty() && !(d.is_withheld || d.is_trashed) {
            ui.muted("This submission has no downloadable files.");
        }

        if !d.requirements.is_empty() {
            ui.heading("Requirements");
            for r in &d.requirements {
                let kind = match &r.target {
                    RequirementTarget::Framework { framework_id } => {
                        let ok = self.frameworks.iter().any(|f| &f.framework_id == framework_id && f.state != InstalledState::NotInstalled);
                        if ok { "framework · installed".to_string() } else { "framework · install it in Frameworks".to_string() }
                    }
                    RequirementTarget::GameBananaMod { mod_id } => {
                        if self.mods.iter().any(|m| m.gb_mod_id == Some(*mod_id)) { "mod · installed".into() } else { "GameBanana mod".into() }
                    }
                    RequirementTarget::External => "external".into(),
                };
                let mut row = Card::row(r.name.clone()).muted(kind);
                let target = r.target.clone();
                let url = r.url.clone();
                if matches!(target, RequirementTarget::GameBananaMod { .. }) || url.is_some() {
                    let open = ui.btn("Open", move |a| match &target {
                        RequirementTarget::GameBananaMod { mod_id } => a.open_mod(*mod_id),
                        _ => {
                            if let Some(u) = &url {
                                let _ = summ_engine::open_external(u);
                            }
                        }
                    });
                    row = row.action(open);
                }
                ui.card(row);
            }
        }

        ui.heading("Description");
        self.rich_blocks(&mut ui, &d.description, revealed);

        if !d.license_summary.is_empty() {
            ui.heading("Permissions");
            for l in &d.license_summary {
                ui.muted(l.clone());
            }
        }
        if !d.credits.is_empty() {
            ui.heading("Credits");
            for c in &d.credits {
                ui.muted(format!("{} — {}{}", c.group, c.name, c.role.as_ref().map(|r| format!(" ({r})")).unwrap_or_default()));
            }
        }
        ui
    }

    /// Renders sanitized description blocks. Images load from GameBanana's image host only;
    /// other images are shown as links.
    fn rich_blocks(&mut self, ui: &mut Ui, blocks: &[RichBlock], show_images: bool) {
        for b in blocks {
            match b {
                RichBlock::Heading { level, spans } => {
                    let (md, plain) = spans_markdown(spans);
                    ui.rich(format!("**{md}**"), plain, (4 - (*level as i32).clamp(1, 3)).clamp(1, 3), Tone::Normal);
                }
                RichBlock::Paragraph { spans } => {
                    let (md, plain) = spans_markdown(spans);
                    if !plain.trim().is_empty() {
                        ui.rich(md, plain, 0, Tone::Normal);
                    }
                }
                RichBlock::ListItem { ordered, index, depth, spans } => {
                    let (md, plain) = spans_markdown(spans);
                    let indent = "\u{00a0}".repeat(4 * (*depth as usize + 1));
                    let marker = if *ordered { format!("{index}\\.") } else { "•".into() };
                    ui.rich(format!("{indent}{marker} {md}"), format!("{indent}{marker} {plain}"), 0, Tone::Normal);
                }
                RichBlock::Quote { spans } => {
                    let (md, plain) = spans_markdown(spans);
                    ui.rich(format!("│ {md}"), format!("│ {plain}"), 0, Tone::Muted);
                }
                RichBlock::Code { text } => ui.mono(text.clone(), Tone::Normal),
                RichBlock::Rule => ui.divider(),
                RichBlock::Image { url, alt } => {
                    let gb = url.starts_with("https://images.gamebanana.com/") || url.starts_with("https://gamebanana.com/");
                    match (show_images && gb).then(|| self.images.get(url)).flatten() {
                        Some(u) => ui.images(vec![u], true),
                        None => {
                            let label = format!("[image{}]{}", alt.as_ref().map(|a| format!(": {a}")).unwrap_or_default(), if gb { "" } else { " (external)" });
                            if url.starts_with("https://") || url.starts_with("http://") {
                                ui.rich(format!("[{}](<{}>)", md_escape(&label), url.replace(['<', '>', ' '], "")), label, 0, Tone::Muted);
                            } else {
                                ui.muted(label);
                            }
                        }
                    }
                }
            }
        }
    }
}
