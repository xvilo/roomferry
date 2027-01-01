//! Small parts the pop-up is built from.

use gpui::{Hsla, IntoElement, SharedString, div, prelude::*, px, svg};

use super::theme::Theme;

/// The number next to a volume slider.
pub(super) fn level(volume: u8, theme: &Theme) -> impl IntoElement {
    div()
        .w(px(26.))
        .text_xs()
        .text_right()
        .text_color(theme.muted)
        .child(volume.to_string())
}

pub(super) fn icon(name: &str, color: Hsla) -> impl IntoElement {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(16.))
        .flex_none()
        .text_color(color)
}

pub(super) fn icon_button(
    id: impl Into<SharedString>,
    name: &str,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let hover = theme.hover;
    div()
        .id(id.into())
        .p_1p5()
        .flex_none()
        .rounded_md()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon(name, theme.muted))
}

pub(super) fn button(
    id: &'static str,
    label: &'static str,
    primary: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let (background, text) = if primary {
        (theme.accent, theme.on_accent)
    } else {
        (theme.card, theme.text)
    };
    div()
        .id(id)
        .px_3()
        .py_1p5()
        .flex()
        .justify_center()
        .rounded_md()
        .border_1()
        .border_color(if primary { theme.accent } else { theme.border })
        .bg(background)
        .text_color(text)
        .text_sm()
        .cursor_pointer()
        .hover(|s| s.opacity(0.85))
        .child(label)
}

pub(super) fn checkbox(checked: bool, theme: &Theme) -> impl IntoElement {
    div()
        .size(px(16.))
        .flex_none()
        .rounded_sm()
        .border_1()
        .border_color(if checked { theme.accent } else { theme.muted })
        .when(checked, |d| {
            d.bg(theme.accent).child(icon("check", theme.on_accent))
        })
}
