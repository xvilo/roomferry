//! The bottom of the pop-up: the audio device and the start button.

use gpui::{Context, IntoElement, div, prelude::*, px, relative};
use roomferry_audio::{Kind, Source, Support, VirtualDevice, can_mute};

use super::{
    Popup,
    theme::Theme,
    widgets::{button, checkbox, icon},
};
use crate::engine::{Command, Snapshot};

impl Popup {
    pub(super) fn footer(
        &self,
        state: &Snapshot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let needs_driver =
            !state.has_virtual_device() && VirtualDevice::support() == Support::NeedsDriver;
        let can_mute = state.source.as_ref().is_some_and(|s| can_mute(s.kind));
        div()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .children(needs_driver.then(|| Self::driver_hint(theme, cx)))
            .child(Self::chosen_source(state, theme, cx))
            .children(
                self.choosing_source
                    .then(|| Self::source_list(state, theme, cx)),
            )
            .children(can_mute.then(|| Self::mute_option(state.mute_here, theme, cx)))
            .children(
                state
                    .playing_elsewhere()
                    .map(|output| Self::elsewhere_warning(output, theme)),
            )
            .children(
                state
                    .is_streaming()
                    .then(|| Self::level_meter(state.level, theme)),
            )
            .child(Self::actions(state, theme, cx))
    }

    fn driver_hint(theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child("Install a virtual audio device to send sound to Sonos only."),
            )
            .child(
                button("driver", "Install driver", false, theme)
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::InstallDriver))),
            )
    }

    /// The device in use; a click opens the list of the others.
    fn chosen_source(
        state: &Snapshot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let name = state
            .source
            .as_ref()
            .map_or("Choose…".into(), |s| s.name.clone());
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
                    .child(div().text_sm().truncate().child(name)),
            )
            .child(icon("chevron", theme.muted))
    }

    fn source_list(
        state: &Snapshot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let can_install =
            !state.has_virtual_device() && VirtualDevice::support() == Support::Optional;
        let install = if cfg!(windows) {
            "Install VB-Cable virtual device…"
        } else {
            "Install RoomFerry virtual device…"
        };
        let sources: Vec<_> = state
            .sources
            .iter()
            .enumerate()
            .map(|(i, source)| {
                let chosen = state.source.as_ref() == Some(source);
                Self::source_row(i, source, chosen, theme, cx)
            })
            .collect();
        div()
            .id("sources")
            .max_h(px(150.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(sources)
            .children(can_install.then(|| {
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
                    .child(install)
            }))
    }

    fn source_row(
        index: usize,
        source: &Source,
        chosen: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = source.id.clone();
        div()
            .id(("source", index))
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
            .when(source.kind == Kind::Output && !can_mute(source.kind), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted)
                        .child("also plays here"),
                )
            })
            .when(chosen, |d| d.child(icon("check", theme.accent)))
    }

    fn mute_option(
        mute_here: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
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
            .child("Mute this computer while streaming")
    }

    fn elsewhere_warning(output: &Source, theme: &Theme) -> impl IntoElement + use<> {
        div()
            .px_2()
            .text_xs()
            .text_color(theme.warning)
            .child(format!(
                "Sound is going to {}. Choose this device as your output.",
                output.name
            ))
    }

    fn level_meter(level: f32, theme: &Theme) -> impl IntoElement + use<> {
        div()
            .h(px(4.))
            .w_full()
            .rounded_full()
            .bg(theme.border)
            .child(
                div()
                    .h_full()
                    .w(relative(level.clamp(0., 1.)))
                    .rounded_full()
                    .bg(theme.live),
            )
    }

    /// Start or stop, and the way to the system's sound settings.
    fn actions(
        state: &Snapshot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let streaming = state.is_streaming();
        let ready = state.can_start();
        let label = if streaming {
            "Stop streaming"
        } else {
            "Start streaming"
        };
        let route = if cfg!(target_os = "linux") {
            "Use for all sound"
        } else {
            "Sound settings"
        };
        div()
            .flex()
            .gap_2()
            .child(
                button("stream", label, !streaming && ready, theme)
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
            .children((!state.source_is(Kind::System)).then(|| {
                button("route", route, false, theme)
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::RouteSystemAudio)))
            }))
    }
}
