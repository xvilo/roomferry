//! A volume slider that keeps following the mouse outside its own bounds.

use gpui::{
    Bounds, Context, DispatchPhase, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, SharedString, canvas, div, prelude::*, px, relative,
};
use std::{cell::Cell, rc::Rc};

use super::{Popup, theme::Theme};
use crate::engine::Command;

impl Popup {
    pub(super) fn stop_dragging(&mut self, cx: &mut Context<Self>) {
        if self.dragging.take().is_some() {
            cx.notify();
        }
    }

    /// The volume to show: where the slider named `key` is held, or else `volume`.
    pub(super) fn held(&self, key: &str, volume: u8) -> u8 {
        match &self.dragging {
            Some((id, dragged)) if id == key => *dragged,
            _ => volume,
        }
    }

    /// A slider from 0 to 100 that sends `command` as it moves. `key` names it while
    /// it is held.
    pub(super) fn slider(
        &self,
        key: &str,
        volume: u8,
        fill: Hsla,
        theme: &Theme,
        command: impl Fn(u8) -> Command + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let track: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let (measure, down_track) = (track.clone(), track.clone());
        let (id, down_id, on_down) = (key.to_owned(), key.to_owned(), command.clone());
        let volume_at = |x: Pixels, track: Bounds<Pixels>| {
            let fraction = (x - track.left()) / track.size.width.max(px(1.));
            (fraction.clamp(0., 1.) * 100.).round() as u8
        };
        div()
            .id(SharedString::from(format!("slider-{key}")))
            .relative()
            .flex_1()
            .h(px(22.))
            .flex()
            .items_center()
            // Clicking the slider must not also act on what it sits in.
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let volume = volume_at(event.position.x, down_track.get());
                    this.dragging = Some((down_id.clone(), volume));
                    this.send(on_down(volume));
                    cx.notify();
                }),
            )
            .child(
                canvas(move |bounds, _, _| measure.set(bounds), {
                    // Window-level, so a drag continues outside the slider.
                    let this = cx.entity().downgrade();
                    move |_, _, window, _| {
                        // The capture phase, because click handlers stop
                        // the event before it bubbles up.
                        let released = this.clone();
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                let _ = released.update(cx, |this, cx| {
                                    this.stop_dragging(cx);
                                });
                            }
                        });
                        window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                            let _ = this.update(cx, |this, cx| {
                                // Released outside the window.
                                if event.pressed_button != Some(MouseButton::Left) {
                                    this.stop_dragging(cx);
                                }
                                let Some((dragged, current)) = &mut this.dragging else {
                                    return;
                                };
                                let volume = volume_at(event.position.x, track.get());
                                if *dragged == id && *current != volume {
                                    *current = volume;
                                    this.engine.send(command(volume));
                                    cx.notify();
                                }
                            });
                        });
                    }
                })
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(theme.border)
                    .child(
                        div()
                            .h_full()
                            .w(relative(volume as f32 / 100.))
                            .rounded_full()
                            .bg(fill),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(volume as f32 / 100.))
                    .ml(px(-6.))
                    .size(px(12.))
                    .rounded_full()
                    .bg(fill),
            )
    }
}
