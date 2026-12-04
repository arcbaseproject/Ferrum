use gpui::{Div, Hsla, Stateful, div, prelude::*, px, relative, rgb};

pub const ACCENTS: [(&str, u32); 4] = [
    ("Blue", 0x5b8def),
    ("Violet", 0x9d7cf0),
    ("Green", 0x3fb27f),
    ("Orange", 0xe88a3c),
];

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Hsla,
    pub panel: Hsla,
    pub raised: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub danger: Hsla,
    pub warn: Hsla,
    pub ok: Hsla,
}

impl Theme {
    pub fn new(dark: bool, accent: usize) -> Self {
        let c = |x: u32| -> Hsla { rgb(x).into() };
        let accent = c(ACCENTS[accent % ACCENTS.len()].1);
        if dark {
            Self {
                bg: c(0x111214),
                panel: c(0x18191c),
                raised: c(0x222327),
                border: c(0x2c2d32),
                text: c(0xe6e6e8),
                muted: c(0x8b8c93),
                accent,
                on_accent: c(0xffffff),
                danger: c(0xe5534b),
                warn: c(0xd6a03a),
                ok: c(0x3fb27f),
            }
        } else {
            Self {
                bg: c(0xf6f6f7),
                panel: c(0xffffff),
                raised: c(0xececef),
                border: c(0xdcdce0),
                text: c(0x1b1b1f),
                muted: c(0x6b6c73),
                accent,
                on_accent: c(0xffffff),
                danger: c(0xc93c37),
                warn: c(0xa86f0a),
                ok: c(0x1f8a5a),
            }
        }
    }
}

pub fn card(t: &Theme, title: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_4()
        .rounded_lg()
        .bg(t.panel)
        .border_1()
        .border_color(t.border)
        .child(div().text_xs().text_color(t.muted).child(title.to_uppercase()))
}

pub fn button(t: &Theme, id: impl Into<gpui::ElementId>, label: impl Into<gpui::SharedString>) -> Stateful<Div> {
    let hover = t.border;
    div()
        .id(id)
        .px_3()
        .py_1()
        .rounded_md()
        .bg(t.raised)
        .border_1()
        .border_color(t.border)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(label.into())
}

pub fn primary(t: &Theme, id: impl Into<gpui::ElementId>, label: impl Into<gpui::SharedString>) -> Stateful<Div> {
    let a = t.accent;
    button(t, id, label)
        .bg(a)
        .border_color(a)
        .text_color(t.on_accent)
        .hover(move |s| s.bg(a.opacity(0.85)))
}

pub fn badge(color: Hsla, label: impl Into<gpui::SharedString>) -> Div {
    div()
        .px_2()
        .rounded_md()
        .text_xs()
        .bg(color.opacity(0.15))
        .text_color(color)
        .child(label.into())
}

pub fn meter(t: &Theme, frac: f32, color: Hsla) -> Div {
    div().h(px(6.)).w_full().rounded_full().bg(t.raised).child(
        div()
            .h_full()
            .rounded_full()
            .bg(color)
            .w(relative(frac.clamp(0.0, 1.0))),
    )
}

pub fn kv(t: &Theme, k: &'static str, v: impl Into<gpui::SharedString>) -> Div {
    div()
        .flex()
        .justify_between()
        .gap_4()
        .child(div().text_color(t.muted).child(k))
        .child(div().truncate().child(v.into()))
}
