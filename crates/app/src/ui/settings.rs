//! The settings page: the Sonos account, audio, starting, updates and help.

use gpui::{Context, Div, FontWeight, IntoElement, div, prelude::*};
use roomferry_audio::{CAN_MUTE, Support, VirtualDevice};

use super::{
    Popup,
    theme::Theme,
    widgets::{button, checkbox},
};
use crate::{
    config,
    engine::{Command, Connection, Login, Snapshot, Via},
    update::{self, Version},
};

const HELP: &str = "https://github.com/xvilo/roomferry#readme";
const ISSUES: &str = "https://github.com/xvilo/roomferry/issues";

impl Popup {
    pub(super) fn settings_page(
        &self,
        state: &Snapshot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .pb_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                section("Sonos account", account(state), theme)
                    .child(self.login_actions(state, theme, cx)),
            )
            .children(Self::audio(state, theme, cx))
            .child(
                section(
                    "Starting",
                    "With only the icon, so it is there when you want it.",
                    theme,
                )
                .child(option(
                    "start-at-login",
                    "Start when I sign in to this computer",
                    state.start_at_login,
                    {
                        let on = !state.start_at_login;
                        move || Command::SetStartAtLogin(on)
                    },
                    theme,
                    cx,
                )),
            )
            .child(Self::updates(state, theme, cx))
            .child(
                section(
                    "Help",
                    "The guide is on GitHub. The settings folder has the settings file and the log.",
                    theme,
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            button("help", "Open guide", false, theme)
                                .on_click(|_, _, cx| cx.open_url(HELP)),
                        )
                        .child(
                            button("issues", "Report a problem", false, theme)
                                .on_click(|_, _, cx| cx.open_url(ISSUES)),
                        )
                        .child(
                            button("folder", "Open settings folder", false, theme).on_click(
                                |_, _, cx| {
                                    if let Some(folder) = config::path().parent() {
                                        let _ = std::fs::create_dir_all(folder);
                                        cx.open_with_system(folder);
                                    }
                                },
                            ),
                        ),
                ),
            )
    }

    fn audio(state: &Snapshot, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let installed = state.has_virtual_device();
        let driver = match VirtualDevice::SUPPORT {
            Support::BuiltIn => None,
            Support::Optional => (!installed).then_some("Install driver"),
            Support::NeedsDriver if installed => Some("Reinstall driver"),
            Support::NeedsDriver => Some("Install driver"),
        };
        if !CAN_MUTE && driver.is_none() {
            return None;
        }
        let detail = if installed {
            "The virtual audio device is installed. It sends sound to Sonos only."
        } else {
            "A virtual audio device sends sound to Sonos only."
        };
        Some(
            section("Audio", detail, theme)
                .children(CAN_MUTE.then(|| {
                    option(
                        "mute-here-setting",
                        "Mute this computer while streaming",
                        state.mute_here,
                        {
                            let mute = !state.mute_here;
                            move || Command::SetMuteHere(mute)
                        },
                        theme,
                        cx,
                    )
                }))
                .children(driver.map(|label| {
                    div().flex().child(
                        button("driver-setting", label, false, theme).on_click(
                            cx.listener(|this, _, _, _| this.send(Command::InstallDriver)),
                        ),
                    )
                })),
        )
    }

    fn updates(state: &Snapshot, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let card = section(
            "Updates",
            format!("RoomFerry {}", Version::current()),
            theme,
        );
        if !update::supported() {
            return card.child(
                div()
                    .text_xs()
                    .text_color(theme.muted)
                    .child("This copy doesn't come from a release, so it can't update itself."),
            );
        }
        card.child(option(
            "auto-update",
            "Update automatically",
            state.auto_update,
            || Command::ToggleAutoUpdate,
            theme,
            cx,
        ))
        .child(
            div().flex().child(
                button("check-update", "Check for updates", false, theme)
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::CheckForUpdate))),
            ),
        )
    }
}

fn account(state: &Snapshot) -> &'static str {
    match (state.login, &state.connection) {
        (Login::WaitingForBrowser, _) => "Signing in…",
        (Login::SignedIn, Connection::Connected(Via::Cloud)) => {
            "Signed in. Your speakers are controlled through your Sonos account."
        }
        (Login::SignedIn, _) => "Signed in.",
        (Login::SignedOut, Connection::Connected(Via::Local)) => {
            "Not signed in. Your speakers are controlled over your network, so you don't need to."
        }
        (Login::SignedOut, _) => {
            "Not signed in. You only need this when your system doesn't allow local control."
        }
    }
}

/// A setting that is on or off. `command` makes what a click sends.
fn option(
    id: &'static str,
    label: &'static str,
    checked: bool,
    command: impl Fn() -> Command + 'static,
    theme: &Theme,
    cx: &mut Context<Popup>,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .py_1()
        .flex()
        .items_center()
        .gap_2()
        .text_sm()
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, _| this.send(command())))
        .child(checkbox(checked, theme))
        .child(label)
}

fn section(title: &'static str, detail: impl IntoElement, theme: &Theme) -> Div {
    div()
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .rounded_lg()
        .bg(theme.card)
        .border_1()
        .border_color(theme.border)
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
        .child(div().text_xs().text_color(theme.muted).child(detail))
}
