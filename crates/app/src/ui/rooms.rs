//! The list of rooms and groups, and what is shown when there are none.

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, IntoElement, SharedString, div, prelude::*, px,
};
use roomferry_sonos::{Group, PlayState};

use super::{
    Popup,
    theme::Theme,
    widgets::{button, checkbox, icon_button, level},
};
use crate::{
    config,
    engine::{Command, Connection, Login, Snapshot, Streaming},
};

impl Popup {
    pub(super) fn group_card(
        &self,
        state: &Snapshot,
        group: &Group,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = state.selected.as_ref() == Some(&group.coordinator);
        let expanded = self.expanded.as_ref().is_some_and(|id| group.contains(id));
        let status = match (selected, state.streaming, group.state) {
            (true, Streaming::Live, _) => "Playing this computer",
            (true, Streaming::Connecting, _) => "Connecting…",
            (_, _, PlayState::Playing) => "Playing",
            _ if selected => "Selected",
            _ => "Idle",
        };
        let room = group.coordinator.clone();
        let toggle_room = group.coordinator.clone();
        let mut card = div()
            .id(SharedString::from(format!("group-{}", group.id)))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .bg(theme.card)
            .border_1()
            .border_color(if selected { theme.accent } else { theme.border })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                this.send(Command::Select(room.clone()));
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(group.name()),
                            )
                            .child(div().text_xs().text_color(theme.muted).child(status)),
                    )
                    .child(
                        icon_button(format!("rooms-{}", group.id), "group", theme)
                            .when(expanded, |b| b.bg(theme.hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.expanded = (!expanded).then(|| toggle_room.clone());
                                cx.notify();
                            })),
                    ),
            );
        if let Some(volume) = group.volume {
            card = card.child(self.volume_row(group, volume, theme, cx));
        }
        if expanded {
            card = card.child(self.room_list(state, group, theme, cx));
        }
        card
    }

    pub(super) fn volume_row(
        &self,
        group: &Group,
        volume: u8,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let volume = self.held(&group.id, volume);
        let fill = if group.muted {
            theme.muted
        } else {
            theme.accent
        };
        let (id, mute_id, muted) = (group.id.clone(), group.id.clone(), group.muted);
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                icon_button(
                    format!("mute-{}", group.id),
                    if muted { "mute" } else { "volume" },
                    theme,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.send(Command::Mute {
                        group: mute_id.clone(),
                        muted: !muted,
                    });
                })),
            )
            .child(self.slider(
                &group.id,
                volume,
                fill,
                theme,
                move |volume| Command::Volume {
                    group: id.clone(),
                    volume,
                },
                cx,
            ))
            .child(level(volume, theme))
    }

    pub(super) fn room_list(
        &self,
        state: &Snapshot,
        group: &Group,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut rooms: Vec<_> = state
            .groups
            .iter()
            .filter(|g| g.household() == group.household())
            .flat_map(|g| g.members.iter().map(move |p| (p, g.id == group.id)))
            .collect();
        rooms.sort_by_key(|(p, _)| p.name.to_lowercase());
        div()
            .pt_1()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(theme.border)
            .children(rooms.into_iter().map(|(player, member)| {
                // A group can't be empty, so its last room has nothing to toggle.
                let locked = member && group.members.len() == 1;
                // Rooms that play together can each be louder or softer than the rest.
                let volume = player.volume.filter(|_| member && !locked);
                let (id, group_id) = (player.id.clone(), group.id.clone());
                div()
                    .id(SharedString::from(format!("room-{}", player.id)))
                    .px_1()
                    .py_1p5()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .text_sm()
                    .when(locked, |d| d.text_color(theme.muted).cursor_default())
                    .when(!locked, |d| d.hover(|s| s.bg(theme.hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if locked {
                            return;
                        }
                        let player = id.clone();
                        if member {
                            // Keep the list open on the rooms that stay behind.
                            this.expanded = this.heir(&group_id, &player);
                            this.send(Command::Leave { player });
                        } else {
                            this.send(Command::Join {
                                player,
                                group: group_id.clone(),
                            });
                        }
                    }))
                    .child(checkbox(member, theme))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(volume.is_none(), |d| d.flex_1())
                            .when(volume.is_some(), |d| d.w(px(104.)))
                            .child(player.name.clone()),
                    )
                    .when_some(volume, |row, volume| {
                        let volume = self.held(&player.id, volume);
                        let fill = if group.muted {
                            theme.muted
                        } else {
                            theme.accent
                        };
                        let target = player.id.clone();
                        row.child(self.slider(
                            &player.id,
                            volume,
                            fill,
                            theme,
                            move |volume| Command::PlayerVolume {
                                player: target.clone(),
                                volume,
                            },
                            cx,
                        ))
                        .child(level(volume, theme))
                    })
            }))
    }

    pub(super) fn heir(&self, group: &str, leaving: &str) -> Option<String> {
        let state = self.engine.snapshot();
        let group = state.groups.iter().find(|g| g.id == group)?;
        group
            .members
            .iter()
            .find(|p| p.id != leaving)
            .map(|p| p.id.clone())
    }

    /// Shown in place of the rooms when there are none.
    pub(super) fn empty(
        &self,
        state: &Snapshot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, detail): (&str, String) = match &state.connection {
            Connection::Searching | Connection::Connected(_) => {
                return div()
                    .py_8()
                    .text_sm()
                    .text_center()
                    .text_color(theme.muted)
                    .child("Looking for Sonos on your network…")
                    .into_any_element();
            }
            Connection::NoPlayers => (
                "No Sonos found",
                "Check that this computer is on the same network as your speakers.".into(),
            ),
            Connection::LoginRequired => (
                "Sign in to Sonos",
                "Your system doesn't allow local control, so RoomFerry needs your Sonos account."
                    .into(),
            ),
            Connection::Failed(e) => ("Can't connect to Sonos", e.clone()),
        };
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
            .child(self.login_actions(state, theme, cx))
            .into_any_element()
    }

    pub(super) fn login_actions(
        &self,
        state: &Snapshot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let row = div().pt_1().flex().flex_wrap().gap_2();
        let retry = button("retry", "Try again", false, theme)
            .on_click(cx.listener(|this, _, _, _| this.send(Command::Refresh)));
        match state.login {
            Login::SignedIn => row.child(retry).child(
                button("sign-out", "Sign out", false, theme)
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::SignOut))),
            ),
            Login::SignedOut => row
                .child(
                    button("sign-in", "Sign in", true, theme)
                        .on_click(cx.listener(|this, _, _, _| this.send(Command::SignIn))),
                )
                .child(retry),
            Login::WaitingForBrowser => row
                .child(div().w_full().text_xs().text_color(theme.muted).child(
                    "Finish in your browser. If nothing happens here, copy the address of the final page and paste it.",
                ))
                .child(button("paste", "Paste address", true, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                            this.send(Command::FinishSignIn(text));
                        }
                    },
                )))
                .child(
                    button("cancel", "Cancel", false, theme)
                        .on_click(cx.listener(|this, _, _, _| this.send(Command::CancelSignIn))),
                ),
            Login::NotConfigured => row
                .child(div().w_full().text_xs().text_color(theme.muted).child(
                    "Signing in needs Sonos developer keys in the settings file.",
                ))
                .child(button("settings", "Open settings file", false, theme).on_click(
                    |_, _, cx| {
                        let path = config::path();
                        config::Config::update(&path, |_| {});
                        cx.open_with_system(&path);
                    },
                ))
                .child(
                    button("sign-in", "Sign in", false, theme)
                        .on_click(cx.listener(|this, _, _, _| this.send(Command::SignIn))),
                )
                .child(retry),
        }
    }
}
