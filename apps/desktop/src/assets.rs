//! Icons used by gpui-component widgets. Simple stroke icons drawn for SUMM.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

fn svg(body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    )
}

fn icon(name: &str) -> Option<String> {
    let body = match name {
        "close" => r#"<path d="M6 6l12 12M18 6L6 18"/>"#,
        "check" => r#"<path d="M5 12l5 5L19 7"/>"#,
        "chevron-down" => r#"<path d="M6 9l6 6 6-6"/>"#,
        "chevron-up" => r#"<path d="M6 15l6-6 6 6"/>"#,
        "chevron-left" => r#"<path d="M15 6l-6 6 6 6"/>"#,
        "chevron-right" => r#"<path d="M9 6l6 6-6 6"/>"#,
        "plus" => r#"<path d="M12 5v14M5 12h14"/>"#,
        "minus" => r#"<path d="M5 12h14"/>"#,
        "search" => r#"<circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/>"#,
        "info" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7.5v.5"/>"#,
        "circle-check" => r#"<circle cx="12" cy="12" r="9"/><path d="M8 12l3 3 5-6"/>"#,
        "circle-x" => r#"<circle cx="12" cy="12" r="9"/><path d="M9 9l6 6M15 9l-6 6"/>"#,
        "triangle-alert" => r#"<path d="M12 3l10 18H2z"/><path d="M12 10v5M12 18v.5"/>"#,
        "loader" => r#"<path d="M12 3v4M12 17v4M3 12h4M17 12h4M5.6 5.6l2.8 2.8M15.6 15.6l2.8 2.8M5.6 18.4l2.8-2.8M15.6 8.4l2.8-2.8"/>"#,
        "inbox" => r#"<path d="M3 13l3-8h12l3 8v6H3z"/><path d="M3 13h5l1 3h6l1-3h5"/>"#,
        "eye" => r#"<path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>"#,
        "external-link" => r#"<path d="M14 4h6v6M20 4l-9 9"/><path d="M18 14v6H4V6h6"/>"#,
        "folder" => r#"<path d="M3 6h6l2 2h10v11H3z"/>"#,
        "settings" => r#"<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1"/>"#,
        "sun" => r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.5 1.5M17.5 17.5L19 19M5 19l1.5-1.5M17.5 6.5L19 5"/>"#,
        "moon" => r#"<path d="M20 14.5A8 8 0 019.5 4 8 8 0 1020 14.5z"/>"#,
        "asterisk" => r#"<path d="M12 4v16M5 8l14 8M19 8L5 16"/>"#,
        "case-sensitive" => r#"<path d="M3 17l4-10 4 10M4.5 13h5M15 11a3 3 0 106 0v6"/>"#,
        "replace" => r#"<path d="M4 7h12l-3-3M20 17H8l3 3"/>"#,
        "panel-left-open" | "panel-left-close" => r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/>"#,
        "panel-right-open" | "panel-right-close" => r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M15 4v16"/>"#,
        "arrow-up" => r#"<path d="M12 19V5M6 11l6-6 6 6"/>"#,
        "arrow-down" => r#"<path d="M12 5v14M6 13l6 6 6-6"/>"#,
        "arrow-left" => r#"<path d="M19 12H5M11 6l-6 6 6 6"/>"#,
        "arrow-right" => r#"<path d="M5 12h14M13 6l6 6-6 6"/>"#,
        _ => return None,
    };
    Some(svg(body))
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path.strip_prefix("icons/").and_then(|p| p.strip_suffix(".svg"));
        Ok(name.and_then(icon).map(|s| Cow::Owned(s.into_bytes())))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(vec![])
    }
}
