//! The top of the pop-up: name, status, notices and updates.

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, px};

use super::{
    Popup,
    theme::Theme,
    widgets::{button, icon_button},
};
use crate::{
    engine::{Command, Snapshot, Tone, Update},
    update::Version,
};

impl Popup {
    pub(super) fn header(
        &self,
        state: &Snapshot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (tone, status) = state.status();
        let color = match tone {
            Tone::Good => theme.live,
            Tone::Attention => theme.warning,
            Tone::Quiet => theme.muted,
        };
        div()
            .px_4()
            .py_3()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("RoomFerry"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .text_color(theme.muted)
                            .child(div().size(px(7.)).rounded_full().bg(color))
                            .child(status),
                    ),
            )
            .child(div().flex_1())
            .child(
                icon_button(
                    "settings",
                    if self.settings { "close" } else { "settings" },
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings = !this.settings;
                    cx.notify();
                })),
            )
            .child(icon_button("quit", "power", theme).on_click({
                let engine = self.engine.clone();
                move |_, _, cx| {
                    let engine = engine.clone();
                    cx.spawn(async move |cx| {
                        cx.background_executor()
                            .spawn(async move { engine.shutdown() })
                            .await;
                        cx.update(|cx| cx.quit());
                    })
                    .detach();
                }
            }))
    }

    pub(super) fn notice(
        &self,
        text: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .mx_3()
            .mb_2()
            .p_2()
            .pl_3()
            .flex()
            .gap_2()
            .justify_between()
            .rounded_lg()
            .border_1()
            .border_color(theme.warning)
            .text_xs()
            .child(div().flex_1().min_w_0().child(text.to_owned()))
            .child(
                icon_button("dismiss", "close", theme)
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::DismissNotice))),
            )
    }

    pub(super) fn update_row(
        &self,
        update: &Update,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let text = match update {
            Update::None => return None,
            Update::Checking => "Checking for updates…".into(),
            Update::UpToDate => format!("You have the latest version, {}.", Version::current()),
            Update::Ready(version) => format!("Version {version} is ready."),
            Update::Installing => "Updating. RoomFerry restarts in a moment…".into(),
        };
        let row = div()
            .mx_3()
            .mb_2()
            .p_2()
            .pl_3()
            .flex()
            .items_center()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .text_xs()
            .child(div().flex_1().min_w_0().child(text));
        Some(row.when(matches!(update, Update::Ready(_)), |d| {
            d.child(
                button("update", "Restart to update", true, theme)
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::InstallUpdate))),
            )
        }))
    }
}
