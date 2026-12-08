//! A dropdown: a button showing the choice, and a list that opens over the
//! page under it. One is open at a time (`Root::menu_for`); a click anywhere
//! else or Esc closes it.

use std::rc::Rc;

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, MouseButton, MouseDownEvent, ParentElement,
    Styled, anchored, deferred, div, prelude::*, px,
};

use super::{OnPick, Root, c, s};

/// For ▼ ▲ ✓, which the text fonts may lack.
const SYMBOLS: &str = "Segoe UI Symbol";
const MIN_W: f32 = 200.;

impl Root {
    /// `options` to pick from, `selected` shown on the button (or `empty`
    /// when nothing is). `on` gets the index picked.
    pub(super) fn dropdown(
        &self,
        id: &str,
        options: &[String],
        selected: Option<usize>,
        empty: &str,
        enabled: bool,
        cx: &mut Context<Self>,
        on: OnPick,
    ) -> AnyElement {
        let t = self.t;
        let open = enabled && self.menu_for.as_deref() == Some(id);
        let label = selected
            .and_then(|i| options.get(i))
            .cloned()
            .unwrap_or_else(|| empty.to_owned());
        let key = format!("dd-{id}");
        let button = div()
            .id(s(key.clone()))
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w(px(MIN_W))
            .px(px(10.))
            .py(px(5.))
            .rounded(px(8.))
            .border_1()
            .border_color(c(if open { t.accent } else { t.line_strong }))
            .bg(c(t.surface_1))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .child(div().flex_1().min_w(px(0.)).truncate().child(s(label)))
            .child(
                div()
                    .font_family(SYMBOLS)
                    .text_size(px(10.))
                    .text_color(c(t.ink_muted))
                    .child(if open { "▲" } else { "▼" }),
            );
        if !enabled {
            return button.opacity(0.5).into_any_element();
        }
        let toggle = id.to_owned();
        let button = self
            .focusable(&key, button, cx)
            .cursor_pointer()
            .hover(|x| x.bg(c(t.surface_3)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.menu_for = if this.menu_for.as_deref() == Some(toggle.as_str()) {
                    None
                } else {
                    Some(toggle.clone())
                };
                cx.notify();
            }));
        // Clicks inside are the dropdown's own; the window closes it on a
        // click anywhere else.
        let col = div()
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
            )
            .child(button);
        if !open {
            return col.into_any_element();
        }

        let mut list = div()
            .id(s(format!("{key}-list")))
            .flex()
            .flex_col()
            .gap(px(2.))
            .mt(px(4.))
            .p(px(4.))
            .min_w(px(MIN_W))
            .max_h(px(320.))
            .overflow_y_scroll()
            .rounded(px(8.))
            .border_1()
            .border_color(c(t.line_strong))
            .bg(c(t.surface_1))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
            );
        for (i, label) in options.iter().enumerate() {
            let on_it = selected == Some(i);
            let item_key = format!("{key}-{i}");
            let on = Rc::clone(&on);
            let item = div()
                .id(s(item_key.clone()))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .hover(|x| x.bg(c(t.surface_3)))
                .text_color(c(if on_it { t.accent } else { t.ink }))
                .when(on_it, |d| d.font_weight(FontWeight::MEDIUM))
                .child(
                    div()
                        .w(px(14.))
                        .flex_none()
                        .font_family(SYMBOLS)
                        .text_color(c(t.accent))
                        .child(if on_it { "✓" } else { "" }),
                )
                .child(div().min_w(px(0.)).truncate().child(s(label.clone())))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.menu_for = None;
                    if !on_it {
                        on(this, i, cx);
                    }
                    cx.notify();
                }));
            list = list.child(self.focusable(&item_key, item, cx));
        }
        col.child(
            deferred(anchored().snap_to_window_with_margin(px(8.)).child(list)).with_priority(1),
        )
        .into_any_element()
    }

    /// Esc or a click elsewhere closes an open dropdown. True if one was open.
    pub(super) fn close_dropdown(&mut self) -> bool {
        self.menu_for.take().is_some()
    }
}
