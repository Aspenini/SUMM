//! Converts GameBanana description HTML into [`RichBlock`]s that frontends render with
//! native widgets. Scripts, styles, embeds, forms, event handlers and non-HTTP(S) links are
//! dropped; nothing is ever rendered as HTML.

use scraper::{Html, Node};
use summ_core::model::{RichBlock, RichSpan};

#[derive(Clone, Default)]
struct Style {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    code: bool,
    link: Option<String>,
}

enum ListKind {
    Ordered(u32),
    Unordered,
}

struct Builder {
    blocks: Vec<RichBlock>,
    spans: Vec<RichSpan>,
    lists: Vec<ListKind>,
    pending_item: Option<(bool, u32, u8)>,
    heading: Option<u8>,
    quote: u32,
}

const DROP: &[&str] = &[
    "script", "style", "iframe", "object", "embed", "form", "input", "button", "select", "textarea", "svg", "math", "noscript", "head",
    "template", "video", "audio", "canvas", "link", "meta",
];

/// Makes a URL absolute and accepts only `http`/`https`.
pub fn safe_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let base = url::Url::parse("https://gamebanana.com/").expect("static url");
    let u = if raw.starts_with("//") { url::Url::parse(&format!("https:{raw}")).ok()? } else { base.join(raw).ok()? };
    match u.scheme() {
        "http" | "https" if u.host_str().is_some() => Some(u.to_string()),
        _ => None,
    }
}

impl Builder {
    fn push_text(&mut self, text: &str, style: &Style) {
        let mut collapsed = String::with_capacity(text.len());
        let mut last_space = self.spans.last().map(|s| s.text.ends_with(' ')).unwrap_or(true);
        for c in text.chars() {
            if c.is_whitespace() && !style.code {
                if !last_space {
                    collapsed.push(' ');
                    last_space = true;
                }
            } else {
                collapsed.push(c);
                last_space = false;
            }
        }
        if collapsed.is_empty() {
            return;
        }
        if let Some(prev) = self.spans.last_mut() {
            if prev.bold == style.bold
                && prev.italic == style.italic
                && prev.underline == style.underline
                && prev.strike == style.strike
                && prev.code == style.code
                && prev.link == style.link
            {
                prev.text.push_str(&collapsed);
                return;
            }
        }
        self.spans.push(RichSpan {
            text: collapsed,
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            strike: style.strike,
            code: style.code,
            link: style.link.clone(),
        });
    }

    fn flush(&mut self) {
        let mut spans = std::mem::take(&mut self.spans);
        if let Some(first) = spans.first_mut() {
            first.text = first.text.trim_start().to_string();
        }
        if let Some(last) = spans.last_mut() {
            last.text = last.text.trim_end().to_string();
        }
        spans.retain(|s| !s.text.is_empty());
        if spans.is_empty() {
            return;
        }
        let block = if let Some(level) = self.heading {
            RichBlock::Heading { level, spans }
        } else if let Some((ordered, index, depth)) = self.pending_item.take() {
            RichBlock::ListItem { ordered, index, depth, spans }
        } else if self.quote > 0 {
            RichBlock::Quote { spans }
        } else {
            RichBlock::Paragraph { spans }
        };
        self.blocks.push(block);
    }

    fn walk(&mut self, node: ego_tree::NodeRef<'_, Node>, style: &Style) {
        for child in node.children() {
            match child.value() {
                Node::Text(t) => self.push_text(t, style),
                Node::Element(el) => {
                    let name = el.name();
                    if DROP.contains(&name) {
                        continue;
                    }
                    let mut s = style.clone();
                    match name {
                        "b" | "strong" => s.bold = true,
                        "i" | "em" | "cite" => s.italic = true,
                        "u" | "ins" => s.underline = true,
                        "s" | "strike" | "del" => s.strike = true,
                        "code" | "kbd" | "samp" => s.code = true,
                        "a" => s.link = el.attr("href").and_then(safe_url),
                        _ => {}
                    }
                    match name {
                        "br" => {
                            self.flush();
                        }
                        "hr" => {
                            self.flush();
                            self.blocks.push(RichBlock::Rule);
                        }
                        "img" => {
                            if let Some(url) = el.attr("src").and_then(safe_url) {
                                self.flush();
                                let alt = el.attr("alt").map(str::trim).filter(|a| !a.is_empty()).map(str::to_string);
                                self.blocks.push(RichBlock::Image { url, alt });
                            }
                        }
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                            self.flush();
                            self.heading = Some(name[1..].parse().unwrap_or(2));
                            self.walk(child, &Style { bold: true, ..s });
                            self.flush();
                            self.heading = None;
                        }
                        "pre" => {
                            self.flush();
                            let text: String = child.descendants().filter_map(|d| d.value().as_text().map(|t| t.to_string())).collect();
                            let text = text.trim_matches('\n').to_string();
                            if !text.trim().is_empty() {
                                self.blocks.push(RichBlock::Code { text });
                            }
                        }
                        "ul" | "ol" => {
                            self.flush();
                            self.lists.push(if name == "ol" { ListKind::Ordered(0) } else { ListKind::Unordered });
                            self.walk(child, &s);
                            self.flush();
                            self.lists.pop();
                        }
                        "li" => {
                            self.flush();
                            let depth = self.lists.len().saturating_sub(1) as u8;
                            let (ordered, index) = match self.lists.last_mut() {
                                Some(ListKind::Ordered(n)) => {
                                    *n += 1;
                                    (true, *n)
                                }
                                _ => (false, 0),
                            };
                            self.pending_item = Some((ordered, index, depth));
                            self.walk(child, &s);
                            self.flush();
                            self.pending_item = None;
                        }
                        "blockquote" => {
                            self.flush();
                            self.quote += 1;
                            self.walk(child, &s);
                            self.flush();
                            self.quote -= 1;
                        }
                        "p" | "div" | "section" | "article" | "header" | "footer" | "table" | "tr" | "center" | "figure" | "figcaption" | "dl" | "dt"
                        | "dd" | "details" | "summary" => {
                            self.flush();
                            self.walk(child, &s);
                            self.flush();
                        }
                        "td" | "th" => {
                            self.walk(child, &s);
                            self.push_text("  ", &Style::default());
                        }
                        _ => self.walk(child, &s),
                    }
                }
                _ => {}
            }
        }
    }
}

/// Sanitizes HTML into native blocks.
pub fn to_blocks(html: &str) -> Vec<RichBlock> {
    let doc = Html::parse_fragment(html);
    let mut b = Builder { blocks: Vec::new(), spans: Vec::new(), lists: Vec::new(), pending_item: None, heading: None, quote: 0 };
    b.walk(doc.tree.root(), &Style::default());
    b.flush();
    b.blocks
}

/// Plain text of HTML (for short summaries and license text).
pub fn to_plain(html: &str) -> String {
    to_blocks(html)
        .iter()
        .filter_map(|b| match b {
            RichBlock::Heading { spans, .. } | RichBlock::Paragraph { spans } | RichBlock::ListItem { spans, .. } | RichBlock::Quote { spans } => {
                Some(spans.iter().map(|s| s.text.as_str()).collect::<String>())
            }
            RichBlock::Code { text } => Some(text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_and_structures() {
        let html = r#"<h1>Title</h1>Intro <b>bold</b> <a href="javascript:alert(1)">bad</a> <a href="/mods/5">rel</a>
            <script>alert(1)</script><iframe src="x"></iframe>
            <ul><li>One</li><li>Two<ol><li>Nested</li></ol></li></ul>
            <img src="https://images.gamebanana.com/a.png" onerror="x()" alt="shot"><img src="data:image/png;base64,AA">
            <blockquote>Quoted</blockquote><pre>code  here</pre><hr>"#;
        let b = to_blocks(html);
        assert!(matches!(&b[0], RichBlock::Heading { level: 1, .. }));
        let RichBlock::Paragraph { spans } = &b[1] else { panic!("{b:?}") };
        assert!(spans.iter().any(|s| s.bold && s.text == "bold"));
        assert!(spans.iter().all(|s| s.link.as_deref() != Some("javascript:alert(1)")));
        assert!(spans.iter().any(|s| s.link.as_deref() == Some("https://gamebanana.com/mods/5")));
        assert!(!format!("{b:?}").contains("alert"));
        assert!(b.iter().any(|x| matches!(x, RichBlock::ListItem { ordered: true, depth: 1, index: 1, .. })));
        assert_eq!(b.iter().filter(|x| matches!(x, RichBlock::Image { .. })).count(), 1);
        assert!(b.iter().any(|x| matches!(x, RichBlock::Quote { .. })));
        assert!(b.iter().any(|x| matches!(x, RichBlock::Code { text } if text == "code  here")));
        assert!(matches!(b.last(), Some(RichBlock::Rule)));
    }
}
