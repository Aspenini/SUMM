//! Diagnostics report and sanitized export.

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::{ActiveTheme, h_flex, v_flex};
use summ_engine::summ_core::model::*;

use crate::app::{SummApp, ToastLevel, card, fmt_date, header, muted, small_button};

impl SummApp {
    pub fn render_diagnostics(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let report = self.diagnostics.clone();
        let mut list = v_flex().gap_2();
        let mut last_cat = String::new();
        if let Some(r) = &report {
            for item in &r.items {
                if item.category != last_cat {
                    last_cat = item.category.clone();
                    list = list.child(div().pt_2().text_lg().font_weight(FontWeight::SEMIBOLD).child(item.category.clone()));
                }
                let (color, mark) = match item.level {
                    DiagLevel::Ok => (t.success, "OK"),
                    DiagLevel::Info => (t.muted_foreground, "Info"),
                    DiagLevel::Warning => (t.warning, "Warning"),
                    DiagLevel::Error => (t.danger, "Error"),
                };
                list = list.child(
                    card(cx)
                        .child(h_flex().gap_2().child(div().w(px(70.)).text_sm().text_color(color).child(mark)).child(div().flex_1().font_weight(FontWeight::MEDIUM).child(item.title.clone())))
                        .when(!item.detail.is_empty(), |c| c.child(muted(item.detail.clone(), cx))),
                );
            }
        }
        v_flex()
            .size_full()
            .child(header(
                "Diagnostics",
                report.as_ref().map(|r| format!("Generated {}", fmt_date(r.generated_at))),
                vec![
                    small_button("diag-refresh", "Refresh").on_click(cx.listener(|this, _, _, cx| this.load_diagnostics(cx))).into_any_element(),
                    small_button("diag-copy", "Copy report").on_click(cx.listener(|this, _, _, cx| {
                        this.run("diag-export", cx, |e| Ok(e.export_diagnostics()), |this, text, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            this.toast(ToastLevel::Success, "Sanitized report copied to the clipboard");
                        });
                    }))
                    .into_any_element(),
                    small_button("diag-save", "Save report…").on_click(cx.listener(|this, _, _, cx| {
                        let dir = this.engine.paths().logs_dir.clone();
                        let _ = std::fs::create_dir_all(&dir);
                        let rx = cx.prompt_for_new_path(&dir, Some("summ-diagnostics.txt"));
                        let engine = this.engine.clone();
                        cx.spawn(async move |this, cx| {
                            if let Ok(Ok(Some(path))) = rx.await {
                                let r = std::fs::write(&path, engine.export_diagnostics());
                                let _ = this.update(cx, |this, cx| {
                                    match r {
                                        Ok(_) => this.toast(ToastLevel::Success, format!("Saved {}", path.display())),
                                        Err(e) => this.toast(ToastLevel::Error, e.to_string()),
                                    }
                                    cx.notify();
                                });
                            }
                        })
                        .detach();
                    }))
                    .into_any_element(),
                ],
                cx,
            ))
            .child(
                v_flex()
                    .id("diag-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_6()
                    .py_4()
                    .gap_2()
                    .child(muted("The exported report replaces your user name and home folder, and leaves out keys, credentials, e-mail addresses and URL query strings.", cx))
                    .when_some(report.as_ref().map(|r| r.runtime_note.clone()), |d, n| d.child(div().text_sm().text_color(t.warning).child(n)))
                    .when(report.is_none(), |d| d.child(muted("Collecting…", cx)))
                    .child(list),
            ).into_any_element()
    }
}
