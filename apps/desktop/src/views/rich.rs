//! Native rendering of sanitized GameBanana descriptions.

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::{ActiveTheme, h_flex, v_flex};
use summ_engine::summ_core::model::{RichBlock, RichSpan};

use crate::app::SummApp;

fn spans_element(id: ElementId, spans: &[RichSpan], cx: &App) -> AnyElement {
    let t = cx.theme();
    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut links: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for s in spans {
        let start = text.len();
        text.push_str(&s.text);
        let range = start..text.len();
        let mut h = HighlightStyle::default();
        if s.bold {
            h.font_weight = Some(FontWeight::BOLD);
        }
        if s.italic {
            h.font_style = Some(FontStyle::Italic);
        }
        if s.underline || s.link.is_some() {
            h.underline = Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false });
        }
        if s.strike {
            h.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None });
        }
        if s.code {
            h.background_color = Some(t.muted);
        }
        if let Some(l) = &s.link {
            h.color = Some(t.link);
            links.push((range.clone(), l.clone()));
        }
        if h != HighlightStyle::default() && !range.is_empty() {
            highlights.push((range, h));
        }
    }
    let styled = StyledText::new(text).with_highlights(highlights);
    if links.is_empty() {
        return styled.into_any_element();
    }
    let ranges: Vec<_> = links.iter().map(|(r, _)| r.clone()).collect();
    let urls: Vec<String> = links.into_iter().map(|(_, u)| u).collect();
    InteractiveText::new(id, styled)
        .on_click(ranges, move |i, _, cx| {
            if let Some(u) = urls.get(i) {
                cx.open_url(u);
            }
        })
        .into_any_element()
}

/// Renders blocks. Images load from GameBanana's image host only; others are shown as links.
pub fn render_blocks(blocks: &[RichBlock], show_images: bool, app: &mut SummApp, cx: &mut Context<SummApp>) -> impl IntoElement {
    let mut col = v_flex().gap_2().w_full();
    for (i, b) in blocks.iter().enumerate() {
        let id = ElementId::Name(format!("rich-{i}").into());
        let el: AnyElement = match b {
            RichBlock::Heading { level, spans } => {
                let d = div().font_weight(FontWeight::SEMIBOLD).pt_2();
                let d = match level {
                    1 => d.text_xl(),
                    2 => d.text_lg(),
                    _ => d.text_base(),
                };
                d.child(spans_element(id, spans, cx)).into_any_element()
            }
            RichBlock::Paragraph { spans } => div().text_sm().child(spans_element(id, spans, cx)).into_any_element(),
            RichBlock::ListItem { ordered, index, depth, spans } => h_flex()
                .text_sm()
                .items_start()
                .gap_2()
                .pl(px(16. * (*depth as f32 + 1.)))
                .child(div().flex_shrink_0().child(if *ordered { format!("{index}.") } else { "•".into() }))
                .child(div().flex_1().child(spans_element(id, spans, cx)))
                .into_any_element(),
            RichBlock::Quote { spans } => div()
                .text_sm()
                .pl_3()
                .border_l_2()
                .border_color(cx.theme().border)
                .text_color(cx.theme().muted_foreground)
                .child(spans_element(id, spans, cx))
                .into_any_element(),
            RichBlock::Code { text } => div()
                .text_xs()
                .font_family("monospace")
                .p_2()
                .rounded_md()
                .bg(cx.theme().muted)
                .child(text.clone())
                .into_any_element(),
            RichBlock::Rule => div().h(px(1.)).w_full().bg(cx.theme().border).into_any_element(),
            RichBlock::Image { url, alt } => {
                let gb = url.starts_with("https://images.gamebanana.com/") || url.starts_with("https://gamebanana.com/");
                match (show_images && gb).then(|| app.thumb(url, cx)).flatten() {
                    Some(p) => div().max_w(px(640.)).child(img(p).max_w(px(640.)).object_fit(ObjectFit::Contain)).into_any_element(),
                    None => {
                        let u = url.clone();
                        div()
                            .id(id)
                            .text_xs()
                            .text_color(cx.theme().link)
                            .cursor_pointer()
                            .child(format!("[image{}]", alt.as_ref().map(|a| format!(": {a}")).unwrap_or_default()))
                            .when(!gb, |d| d.child(" (external)"))
                            .on_click(move |_, _, cx| cx.open_url(&u))
                            .into_any_element()
                    }
                }
            }
        };
        col = col.child(el);
    }
    col
}
