//! Discover: GameBanana feeds, search, categories and submission pages.

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;
use gpui_component::{ActiveTheme, Disableable, Selectable, Sizable, h_flex, v_flex};
use summ_engine::summ_core::model::*;

use crate::app::{SummApp, ToastLevel, card, fmt_bytes, fmt_date, header, muted, small_button};

const FEEDS: [(GbFeed, &str); 7] = [
    (GbFeed::Featured, "Featured"),
    (GbFeed::Trending, "Trending"),
    (GbFeed::Latest, "Latest"),
    (GbFeed::Updated, "Updated"),
    (GbFeed::Popular, "Most downloaded"),
    (GbFeed::MostLiked, "Most liked"),
    (GbFeed::MostViewed, "Most viewed"),
];

impl SummApp {
    pub fn load_discover(&mut self, cx: &mut Context<Self>) {
        let feed = self.discover.feed;
        let page = self.discover.page;
        let query = self.discover.query.clone();
        let cat = self.discover.category.as_ref().map(|c| c.id);
        self.run(
            "discover",
            cx,
            move |e| match (query, cat) {
                (Some(q), _) => e.gb_search(&q, page),
                (None, Some(c)) => e.gb_category(c, summ_engine::IndexSort::Updated, page),
                (None, None) => e.gb_feed(feed, page),
            },
            |this, p, _| this.discover.results = Some(p),
        );
        if self.discover.categories.is_empty() {
            self.run("categories", cx, |e| e.gb_categories(), |this, c, _| this.discover.categories = c);
        }
    }

    pub fn open_mod(&mut self, id: u64, cx: &mut Context<Self>) {
        self.discover.listing = None;
        self.run("mod-detail", cx, move |e| e.gb_mod(id), |this, d, _| this.discover.detail = Some(d));
    }

    pub fn download_file(&mut self, mod_id: u64, file_id: u64, cx: &mut Context<Self>) {
        self.run(
            "download",
            cx,
            move |e| e.download_gb_file(mod_id, file_id),
            |this, d, _| {
                this.toast(ToastLevel::Info, format!("Downloading {}", d.file_name));
                if !this.downloads.iter().any(|x| x.id == d.id) {
                    this.downloads.insert(0, d);
                }
            },
        );
    }

    pub fn render_discover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.discover.detail.is_some() {
            return self.render_mod_detail(window, cx).into_any_element();
        }
        let mut feeds = h_flex().gap_1().flex_wrap();
        for (i, (f, label)) in FEEDS.iter().enumerate() {
            let f = *f;
            let selected = self.discover.query.is_none() && self.discover.category.is_none() && self.discover.feed == f;
            feeds = feeds.child(
                Button::new(("feed", i))
                    .small()
                    .when(!selected, |b| b.ghost())
                    .selected(selected)
                    .label(*label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.discover.feed = f;
                        this.discover.query = None;
                        this.discover.category = None;
                        this.discover.page = 1;
                        this.load_discover(cx);
                    })),
            );
        }
        let mut cats = h_flex().gap_1().flex_wrap();
        for (i, c) in self.discover.categories.clone().into_iter().enumerate() {
            let selected = self.discover.category.as_ref().map(|x| x.id) == Some(c.id);
            let label = format!("{} ({})", c.name, c.item_count);
            cats = cats.child(
                Button::new(("cat", i))
                    .xsmall()
                    .when(!selected, |b| b.ghost())
                    .selected(selected)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.discover.category = Some(c.clone());
                        this.discover.query = None;
                        this.discover.page = 1;
                        this.load_discover(cx);
                    })),
            );
        }

        let title = match (&self.discover.query, &self.discover.category) {
            (Some(q), _) => format!("Search: {q}"),
            (None, Some(c)) => format!("Category: {}", c.name),
            _ => "Discover".to_string(),
        };
        let filter_note = match self.settings.mature_filter {
            MatureFilter::Hide => "Content GameBanana marks as mature is hidden (Settings).",
            MatureFilter::Blur => "Mature content is shown with hidden previews.",
            MatureFilter::Show => "Mature content is shown.",
        };
        let results = self.discover.results.clone();
        let mut grid = div().flex().flex_wrap().gap_3();
        if let Some(p) = &results {
            for (i, item) in p.items.iter().enumerate() {
                grid = grid.child(self.render_mod_card(i, item, cx));
            }
        }
        let page = self.discover.page;
        let has_more = results.as_ref().is_some_and(|p| !p.is_complete && !p.items.is_empty());
        let loading = self.is_busy("discover");
        v_flex()
            .size_full()
            .child(header(
                &title,
                Some(filter_note.to_string()),
                vec![
                    div().w(px(320.)).child(Input::new(&self.search_input).cleanable(true)).into_any_element(),
                    small_button("refresh-discover", "Refresh")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.discover.results = None;
                            this.load_discover(cx);
                        }))
                        .into_any_element(),
                ],
                cx,
            ))
            .child(
                v_flex()
                    .id("discover-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_6()
                    .py_4()
                    .gap_3()
                    .child(feeds)
                    .child(cats)
                    .when(loading && results.is_none(), |d| d.child(muted("Loading…", cx)))
                    .when(results.as_ref().is_some_and(|p| p.items.is_empty()), |d| d.child(muted("Nothing to show here.", cx)))
                    .child(grid)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                small_button("prev-page", "Previous")
                                    .disabled(page <= 1 || loading)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.discover.page = this.discover.page.saturating_sub(1).max(1);
                                        this.load_discover(cx);
                                    })),
                            )
                            .child(muted(format!("Page {page}"), cx))
                            .child(
                                small_button("next-page", "Next")
                                    .disabled(!has_more || loading)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.discover.page += 1;
                                        this.load_discover(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_mod_card(&mut self, i: usize, m: &GbModSummary, cx: &mut Context<Self>) -> AnyElement {
        let hidden_preview = m.visibility != ContentVisibility::Show && self.settings.mature_filter != MatureFilter::Show && !self.discover.revealed.contains(&m.id);
        let thumb = if hidden_preview { None } else { m.thumbnail_url.clone().and_then(|u| self.thumb(&u, cx)) };
        let t = cx.theme();
        let id = m.id;
        let preview = div()
            .w_full()
            .h(px(124.))
            .rounded_md()
            .overflow_hidden()
            .bg(t.muted)
            .flex()
            .items_center()
            .justify_center()
            .map(|d| match (&thumb, hidden_preview) {
                (Some(p), _) => d.child(img(p.clone()).w_full().h_full().object_fit(ObjectFit::Cover)),
                (None, true) => d.child(div().text_xs().text_color(t.muted_foreground).child("Content warning — open to view")),
                (None, false) => d,
            });
        let stats = format!(
            "♥ {}{}{}",
            m.likes,
            if m.downloads > 0 { format!(" · ⬇ {}", m.downloads) } else { String::new() },
            if m.date_updated > 0 { format!(" · {}", fmt_date(m.date_updated)) } else { String::new() }
        );
        let category = [m.root_category.clone(), m.sub_category.clone()].into_iter().flatten().collect::<Vec<_>>().join(" › ");
        Button::new(("mod-card", i))
            .ghost()
            .w(px(232.))
            .h_auto()
            .p_2()
            .on_click(cx.listener(move |this, _, _, cx| this.open_mod(id, cx)))
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .items_start()
                    .child(preview)
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(m.name.clone()))
                    .child(div().text_xs().text_color(t.muted_foreground).child(format!("by {}", m.submitter)))
                    .when(!category.is_empty(), |d| d.child(div().text_xs().text_color(t.muted_foreground).child(category)))
                    .child(div().text_xs().text_color(t.muted_foreground).child(stats))
                    .when(m.is_obsolete, |d| d.child(div().text_xs().text_color(t.warning).child("Marked obsolete by its author"))),
            ).into_any_element()
    }

    fn render_mod_detail(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let d = self.discover.detail.clone().expect("detail");
        let mod_id = d.summary.id;
        let t = cx.theme().clone();
        let warn = d.summary.visibility != ContentVisibility::Show;
        let revealed = !warn || self.settings.mature_filter == MatureFilter::Show || self.discover.revealed.contains(&mod_id);
        let installed = self.mods.iter().find(|m| m.gb_mod_id == Some(mod_id)).cloned();

        let mut shots = h_flex().gap_2();
        if revealed {
            for (i, url) in d.screenshots.iter().take(6).enumerate() {
                if let Some(p) = self.thumb(url, cx) {
                    shots = shots.child(div().id(("shot", i)).h(px(150.)).rounded_md().overflow_hidden().child(img(p).h_full().object_fit(ObjectFit::Contain)));
                }
            }
        }

        let mut files = v_flex().gap_2();
        if d.is_withheld || d.is_trashed {
            files = files.child(div().text_color(t.danger).child("This submission is withheld or trashed on GameBanana and cannot be downloaded."));
        }
        for (i, f) in d.files.iter().chain(d.archived_files.iter()).enumerate() {
            let file_id = f.id;
            let flagged = f.antivirus_result.as_deref().is_some_and(|a| !a.eq_ignore_ascii_case("clean") && !a.is_empty());
            let listing_open = self.discover.listing.as_ref().map(|(id, _)| *id) == Some(file_id);
            files = files.child(
                card(cx)
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .child(div().font_weight(FontWeight::MEDIUM).child(f.file_name.clone()))
                                    .child(muted(
                                        format!(
                                            "{} · added {} · {} downloads{}{}",
                                            fmt_bytes(f.size),
                                            fmt_date(f.date_added),
                                            f.download_count,
                                            f.version.as_ref().map(|v| format!(" · version {v}")).unwrap_or_default(),
                                            if f.is_archived { " · archived" } else { "" }
                                        ),
                                        cx,
                                    ))
                                    .when_some(f.description.clone(), |d, desc| d.child(muted(desc, cx)))
                                    .when(flagged, |d| d.child(div().text_sm().text_color(t.danger).child("Flagged by GameBanana's antivirus scan — download blocked."))),
                            )
                            .child(
                                small_button(SharedString::from(format!("list-{i}")), if listing_open { "Hide contents" } else { "Contents" }).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if this.discover.listing.as_ref().map(|(id, _)| *id) == Some(file_id) {
                                            this.discover.listing = None;
                                            cx.notify();
                                        } else {
                                            this.run("listing", cx, move |e| e.gb_file_listing(file_id), move |this, l, _| this.discover.listing = Some((file_id, l)));
                                        }
                                    },
                                )),
                            )
                            .child(
                                Button::new(("dl", i))
                                    .small()
                                    .primary()
                                    .label("Download")
                                    .disabled(flagged || d.is_withheld || d.is_trashed)
                                    .on_click(cx.listener(move |this, _, _, cx| this.download_file(mod_id, file_id, cx))),
                            ),
                    )
                    .when(listing_open, |c| {
                        let lines = self.discover.listing.as_ref().map(|(_, l)| l.clone()).unwrap_or_default();
                        c.child(
                            v_flex()
                                .id(("listing", i))
                                .max_h(px(220.))
                                .overflow_y_scroll()
                                .p_2()
                                .rounded_md()
                                .bg(t.muted)
                                .text_xs()
                                .font_family("monospace")
                                .children(lines.into_iter().take(2000).map(|l| div().child(l))),
                        )
                    }),
            );
        }
        if d.files.is_empty() && d.archived_files.is_empty() && !(d.is_withheld || d.is_trashed) {
            files = files.child(muted("This submission has no downloadable files.", cx));
        }

        let mut reqs = v_flex().gap_1();
        for (i, r) in d.requirements.iter().enumerate() {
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
            let target = r.target.clone();
            let url = r.url.clone();
            reqs = reqs.child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(r.name.clone()))
                    .child(muted(kind, cx))
                    .when(matches!(target, RequirementTarget::GameBananaMod { .. }) || url.is_some(), |h| {
                        h.child(small_button(SharedString::from(format!("req-{i}")), "Open").on_click(cx.listener(move |this, _, _, cx| match &target {
                            RequirementTarget::GameBananaMod { mod_id } => this.open_mod(*mod_id, cx),
                            _ => {
                                if let Some(u) = &url {
                                    cx.open_url(u);
                                }
                            }
                        })))
                    }),
            );
        }

        let mut credits = v_flex().gap_0p5();
        for c in &d.credits {
            credits = credits.child(muted(format!("{} — {}{}", c.group, c.name, c.role.as_ref().map(|r| format!(" ({r})")).unwrap_or_default()), cx));
        }
        let profile_url = d.summary.profile_url.clone();
        v_flex()
            .size_full()
            .child(header(
                &d.summary.name,
                Some(format!(
                    "by {} · {} · updated {}{}",
                    d.summary.submitter,
                    [d.summary.root_category.clone(), d.summary.sub_category.clone()].into_iter().flatten().collect::<Vec<_>>().join(" › "),
                    fmt_date(d.summary.date_updated),
                    d.summary.version.as_ref().map(|v| format!(" · version {v}")).unwrap_or_default()
                )),
                vec![
                    small_button("detail-back", "Back").on_click(cx.listener(|this, _, _, cx| {
                        this.discover.detail = None;
                        cx.notify();
                    }))
                    .into_any_element(),
                    small_button("detail-open", "Open on GameBanana").on_click(move |_, _, cx| cx.open_url(&profile_url)).into_any_element(),
                ],
                cx,
            ))
            .child(
                v_flex()
                    .id("detail-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_6()
                    .py_4()
                    .gap_4()
                    .when(warn && !revealed, |d| {
                        d.child(
                            card(cx)
                                .child(div().text_color(t.warning).child("GameBanana shows a content warning for this submission."))
                                .child(small_button("reveal", "Show previews").on_click(cx.listener(move |this, _, _, cx| {
                                    this.discover.revealed.insert(mod_id);
                                    cx.notify();
                                }))),
                        )
                    })
                    .when_some(installed, |d, m| {
                        d.child(card(cx).child(format!(
                            "Installed{}{}",
                            m.version.map(|v| format!(" (version {v})")).unwrap_or_default(),
                            if m.update_available { " — an update is available" } else { "" }
                        )))
                    })
                    .child(shots)
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Files"))
                    .child(files)
                    .when(!d.requirements.is_empty(), |c| c.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Requirements")).child(reqs))
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Description"))
                    .child(crate::views::rich::render_blocks(&d.description, revealed, self, cx))
                    .when(!d.license_summary.is_empty(), |c| {
                        c.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Permissions"))
                            .children(d.license_summary.iter().map(|l| muted(l.clone(), cx)))
                    })
                    .when(!d.credits.is_empty(), |c| c.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Credits")).child(credits)),
            ).into_any_element()
    }
}

