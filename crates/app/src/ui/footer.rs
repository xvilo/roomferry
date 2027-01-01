//! The bottom of the pop-up: the audio device and the start button.

use gpui::{Context, IntoElement, div, prelude::*, px, relative};
use roomferry_audio::{CAN_MUTE, Kind, Support, VirtualDevice};

use super::{
    Popup,
    theme::Theme,
    widgets::{button, checkbox, icon},
};
use crate::engine::{Command, Snapshot, Streaming};

impl Popup {
    pub(super) fn footer(
        &self,
        state: &Snapshot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let streaming = state.streaming != Streaming::Off;
        let ready = state.source.is_some() && state.selected.is_some();
        let has_virtual = state.sources.iter().any(|s| s.kind == Kind::Virtual);
        let source_is = |kind| state.source.as_ref().is_some_and(|s| s.kind == kind);
        // Nothing is heard on Sonos until the system plays to the virtual device.
        let playing_elsewhere = state
            .sources
            .iter()
            .find(|s| state.default_output.as_ref() == Some(&s.id))
            .filter(|s| source_is(Kind::Virtual) && state.source.as_ref() != Some(*s));
        let mute_here = state.mute_here;
        div()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .when(
                !has_virtual && VirtualDevice::SUPPORT == Support::NeedsDriver,
                |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(div().flex_1().min_w_0().child(
                                "Install a virtual audio device to send sound to Sonos only.",
                            ))
                            .child(button("driver", "Install driver", false, theme).on_click(
                                cx.listener(|this, _, _, _| this.send(Command::InstallDriver)),
                            )),
                    )
                },
            )
            .child(
                div()
                    .id("source")
                    .px_2()
                    .py_1p5()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.choosing_source = !this.choosing_source;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted)
                                    .child("Audio device"),
                            )
                            .child(
                                div().text_sm().truncate().child(
                                    state
                                        .source
                                        .as_ref()
                                        .map_or("Choose…".into(), |s| s.name.clone()),
                                ),
                            ),
                    )
                    .child(icon("chevron", theme.muted)),
            )
            .when(self.choosing_source, |d| {
                d.child(
                    div()
                        .id("sources")
                        .max_h(px(150.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .children(state.sources.iter().enumerate().map(|(i, source)| {
                            let id = source.id.clone();
                            let chosen = state.source.as_ref() == Some(source);
                            div()
                                .id(("source", i))
                                .px_2()
                                .py_1()
                                .flex()
                                .items_center()
                                .gap_2()
                                .rounded_md()
                                .text_sm()
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.choosing_source = false;
                                    this.send(Command::SetSource(id.clone()));
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(source.name.clone()),
                                )
                                .when(source.kind == Kind::Output && !CAN_MUTE, |d| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted)
                                            .child("also plays here"),
                                    )
                                })
                                .when(chosen, |d| d.child(icon("check", theme.accent)))
                        }))
                        .when(
                            !has_virtual && VirtualDevice::SUPPORT == Support::Optional,
                            |d| {
                                d.child(
                                    div()
                                        .id("install")
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .text_sm()
                                        .text_color(theme.accent)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme.hover))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.choosing_source = false;
                                            this.send(Command::InstallDriver);
                                            cx.notify();
                                        }))
                                        .child("Install VB-Cable virtual device…"),
                                )
                            },
                        ),
                )
            })
            .when(
                CAN_MUTE && state.source.is_some() && !source_is(Kind::Virtual),
                |d| {
                    d.child(
                        div()
                            .id("mute-here")
                            .px_2()
                            .py_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded_md()
                            .text_sm()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.hover))
                            .on_click(cx.listener(move |this, _, _, _| {
                                this.send(Command::SetMuteHere(!mute_here));
                            }))
                            .child(checkbox(mute_here, theme))
                            .child("Mute this computer while streaming"),
                    )
                },
            )
            .when_some(playing_elsewhere, |d, current| {
                d.child(
                    div()
                        .px_2()
                        .text_xs()
                        .text_color(theme.warning)
                        .child(format!(
                            "Sound is going to {}. Choose this device as your output.",
                            current.name
                        )),
                )
            })
            .when(streaming, |d| {
                d.child(
                    div()
                        .h(px(4.))
                        .w_full()
                        .rounded_full()
                        .bg(theme.border)
                        .child(
                            div()
                                .h_full()
                                .w(relative(state.level.clamp(0., 1.)))
                                .rounded_full()
                                .bg(theme.live),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button(
                            "stream",
                            if streaming {
                                "Stop streaming"
                            } else {
                                "Start streaming"
                            },
                            !streaming && ready,
                            theme,
                        )
                        .flex_1()
                        .when(!ready && !streaming, |b| b.opacity(0.5))
                        .on_click(cx.listener(move |this, _, _, _| {
                            if streaming {
                                this.send(Command::Stop);
                            } else if ready {
                                this.send(Command::Start);
                            }
                        })),
                    )
                    // The system's own sound needs no routing.
                    .when(!source_is(Kind::System), |d| {
                        d.child(
                            button(
                                "route",
                                if cfg!(target_os = "linux") {
                                    "Use for all sound"
                                } else {
                                    "Sound settings"
                                },
                                false,
                                theme,
                            )
                            .on_click(
                                cx.listener(|this, _, _, _| this.send(Command::RouteSystemAudio)),
                            ),
                        )
                    }),
            )
    }
}
