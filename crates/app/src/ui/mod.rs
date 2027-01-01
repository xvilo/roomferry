//! The pop-up window that opens from the tray icon.

mod footer;
mod header;
mod rooms;
mod slider;
mod theme;
mod widgets;
mod window;

use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, AsyncApp, Context, Entity, IntoElement, Pixels, Render, Window,
    div, prelude::*,
};

use crate::engine::{Command, Engine, Login, Snapshot};

#[cfg(windows)]
use self::window::{settle_on_primary, win32_handle};
use self::{
    theme::Theme,
    widgets::button,
    window::{window_kinds, window_options},
};

/// Opens next to the tray: under the icon at `anchor`, or else in the corner where the
/// taskbar or menu bar is.
pub async fn open_popup(
    engine: Engine,
    state: Entity<Snapshot>,
    anchor: Option<Pixels>,
    cx: &mut AsyncApp,
    on_close: impl Fn() + 'static,
) -> anyhow::Result<AnyWindowHandle> {
    let on_close = Rc::new(on_close);
    let mut last_error = None;
    for kind in window_kinds() {
        let (engine, state, on_close) = (engine.clone(), state.clone(), on_close.clone());
        let task = cx.update(|cx| {
            let options = window_options(kind, anchor, cx);
            cx.open_window(options, move |window, cx| {
                cx.new(|cx| Popup::new(engine, state, on_close, window, cx))
            })
        });
        match task.await {
            Ok(handle) => {
                #[cfg(windows)]
                if let Ok(Some(hwnd)) = handle.update(cx, |_, window, _| win32_handle(window)) {
                    // Outside of `update`: moving calls back into GPUI.
                    settle_on_primary(hwnd);
                }
                let _ = cx.update(|cx| {
                    cx.activate(true);
                    handle.update(cx, |_, window, _| window.activate_window())
                });
                return Ok(handle.into());
            }
            Err(e) => last_error = Some(e),
        }
    }
    Err(last_error.expect("at least one window kind"))
}

struct Popup {
    engine: Engine,
    state: Entity<Snapshot>,
    /// Group whose room list is open.
    expanded: Option<String>,
    choosing_source: bool,
    /// Group and volume while the slider is held.
    dragging: Option<(String, u8)>,
}
impl Popup {
    fn new(
        engine: Engine,
        state: Entity<Snapshot>,
        on_close: Rc<dyn Fn()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        // For screenshots and UI work.
        if std::env::var_os("ROOMFERRY_KEEP_OPEN").is_none() {
            let mut was_active = false;
            cx.observe_window_activation(window, move |_, window, _| {
                if window.is_window_active() {
                    was_active = true;
                } else if was_active {
                    window.remove_window();
                }
            })
            .detach();
        }
        cx.on_release(move |_, _| on_close()).detach();
        Self {
            engine,
            state,
            expanded: None,
            choosing_source: false,
            dragging: None,
        }
    }

    fn send(&self, command: Command) {
        self.engine.send(command);
    }
}

impl Render for Popup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let state = self.state.read(cx).clone();
        let cards: Vec<AnyElement> = if state.groups.is_empty() {
            vec![self.empty(&state, &theme, cx)]
        } else {
            state
                .groups
                .iter()
                .map(|group| {
                    self.group_card(&state, group, &theme, cx)
                        .into_any_element()
                })
                .collect()
        };
        let signed_in = state.login == Login::SignedIn && !state.groups.is_empty();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .text_color(theme.text)
            .font_family(".SystemUIFont")
            .child(self.header(&state, &theme))
            .when_some(state.notice.as_ref(), |d, notice| {
                d.child(self.notice(notice, &theme, cx))
            })
            .children(self.update_row(&state.update, &theme, cx))
            .child(
                div()
                    .id("groups")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_3()
                    .pb_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(cards)
                    .when(signed_in, |d| {
                        d.child(
                            button("sign-out", "Sign out of Sonos", false, &theme)
                                .on_click(cx.listener(|this, _, _, _| this.send(Command::SignOut))),
                        )
                    }),
            )
            .child(self.footer(&state, &theme, cx))
    }
}
