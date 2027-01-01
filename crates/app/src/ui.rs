use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, AnyWindowHandle, App, AsyncApp, Bounds, ClickEvent, Context, DispatchPhase, Entity,
    FontWeight, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Render, SharedString, Window, WindowAppearance, WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions, canvas, div, point, prelude::*, px, relative, rgb,
    size, svg,
};
use roomferry_audio::{CAN_MUTE, Kind, Support, VirtualDevice};
use roomferry_sonos::{Group, PlayState};

use crate::{
    config,
    engine::{Command, Connection, Engine, Login, Snapshot, Streaming, Update, Via},
    update::Version,
};

const WIDTH: Pixels = px(348.);
const HEIGHT: Pixels = px(540.);
const MARGIN: Pixels = px(12.);

struct Theme {
    background: Hsla,
    card: Hsla,
    hover: Hsla,
    border: Hsla,
    text: Hsla,
    muted: Hsla,
    accent: Hsla,
    on_accent: Hsla,
    live: Hsla,
    warning: Hsla,
}

impl Theme {
    fn of(window: &Window) -> Self {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let c = |light: u32, dark_value: u32| rgb(if dark { dark_value } else { light }).into();
        Self {
            background: c(0xf6f6f7, 0x1d1e20),
            card: c(0xffffff, 0x292a2d),
            hover: c(0xececef, 0x36373b),
            border: c(0xdcdce0, 0x3a3b3f),
            text: c(0x1b1c1e, 0xf1f1f3),
            muted: c(0x63666d, 0xa3a6ad),
            accent: c(0x2563eb, 0x5b93f8),
            on_accent: c(0xffffff, 0x0c1526),
            live: c(0x18874a, 0x43c77d),
            warning: c(0x9a5b00, 0xf0b34a),
        }
    }
}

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

#[cfg(windows)]
fn win32_handle(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// Windows creates a window on the monitor of its choice. If that one is scaled
/// differently from the primary monitor, GPUI's placement moves the window across
/// and Windows rescales the size, which already was right. So move it over while it
/// is hidden; GPUI then places and shows it without a change of scale.
#[cfg(windows)]
fn settle_on_primary(hwnd: isize) {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos},
    };
    // The primary monitor's origin is always 0, 0.
    // SAFETY: a plain call on a window this thread just created.
    let moved = unsafe {
        SetWindowPos(
            HWND(hwnd as _),
            None,
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    if let Err(e) = moved {
        log::warn!("could not position the window: {e}");
    }
}

/// Window kinds to try, best first.
fn window_kinds() -> Vec<WindowKind> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        use gpui::layer_shell::*;
        // Wayland clients can't position normal windows. GNOME lacks this protocol
        // and falls back to a plain window.
        return vec![
            WindowKind::LayerShell(LayerShellOptions {
                namespace: "roomferry".into(),
                layer: Layer::Top,
                anchor: Anchor::TOP | Anchor::RIGHT,
                margin: Some((MARGIN, MARGIN, px(0.), px(0.))),
                keyboard_interactivity: KeyboardInteractivity::OnDemand,
                ..Default::default()
            }),
            WindowKind::Normal,
        ];
    }
    vec![WindowKind::PopUp]
}

/// Left edge of a pop-up of `width` centred on `center`, kept inside `free`.
fn centered(center: Pixels, width: Pixels, free: Bounds<Pixels>) -> Pixels {
    (center - width / 2.)
        .min(free.right() - width - MARGIN)
        .max(free.left() + MARGIN)
}

fn window_options(kind: WindowKind, anchor: Option<Pixels>, cx: &App) -> WindowOptions {
    let display = cx.primary_display();
    let bounds = display.as_ref().map(|display| {
        let (full, free) = (display.bounds(), display.visible_bounds());
        let size = size(WIDTH, HEIGHT.min(free.size.height - MARGIN * 2.));
        let bar_on_top = free.top() > full.top();
        let bar_on_left = free.left() > full.left();
        // shortcut: an icon on another display's menu bar gets the corner of the primary
        // one; follow it there once GPUI tells where its displays are.
        let anchor = anchor.filter(|x| (full.left()..full.right()).contains(x));
        let x = match anchor {
            Some(center) => centered(center, size.width, free),
            None if bar_on_left => free.left() + MARGIN,
            None => free.right() - size.width - MARGIN,
        };
        let y = if bar_on_top || cfg!(target_os = "macos") {
            free.top() + MARGIN
        } else {
            free.bottom() - size.height - MARGIN
        };
        WindowBounds::Windowed(Bounds {
            origin: point(x, y),
            size,
        })
    });
    WindowOptions {
        window_bounds: bounds,
        titlebar: None,
        display_id: display.map(|d| d.id()),
        window_background: WindowBackgroundAppearance::Opaque,
        kind,
        // Shown by `open_popup` once it is on the right monitor.
        show: !cfg!(windows),
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        app_id: Some("roomferry".into()),
        ..Default::default()
    }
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

    fn stop_dragging(&mut self, cx: &mut Context<Self>) {
        if self.dragging.take().is_some() {
            cx.notify();
        }
    }

    fn header(&self, state: &Snapshot, theme: &Theme) -> impl IntoElement {
        let (color, status): (Hsla, SharedString) = match (&state.connection, state.streaming) {
            (_, Streaming::Live) => (theme.live, "Streaming to Sonos".into()),
            (_, Streaming::Connecting) => (theme.warning, "Waiting for Sonos to connect…".into()),
            (Connection::Searching, _) => (theme.muted, "Looking for Sonos…".into()),
            (Connection::Connected(via), _) => {
                let rooms: usize = state.groups.iter().map(|g| g.members.len()).sum();
                let suffix = if *via == Via::Cloud {
                    " via your account"
                } else {
                    ""
                };
                let plural = if rooms == 1 { "" } else { "s" };
                (
                    theme.live,
                    format!("Connected to {rooms} room{plural}{suffix}").into(),
                )
            }
            (Connection::NoPlayers, _) => (theme.warning, "No Sonos found".into()),
            (Connection::LoginRequired, _) => (theme.warning, "Sign-in required".into()),
            (Connection::Failed(_), _) => (theme.warning, "Connection problem".into()),
        };
        div()
            .px_4()
            .py_3()
            .flex()
            .items_center()
            .justify_between()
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

    fn notice(&self, text: &str, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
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

    fn update_row(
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

    fn group_card(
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

    /// The volume to show: where the slider named `key` is held, or else `volume`.
    fn held(&self, key: &str, volume: u8) -> u8 {
        match &self.dragging {
            Some((id, dragged)) if id == key => *dragged,
            _ => volume,
        }
    }

    fn volume_row(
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

    /// A slider from 0 to 100 that sends `command` as it moves. `key` names it while
    /// it is held.
    fn slider(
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

    fn room_list(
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

    fn heir(&self, group: &str, leaving: &str) -> Option<String> {
        let state = self.engine.snapshot();
        let group = state.groups.iter().find(|g| g.id == group)?;
        group
            .members
            .iter()
            .find(|p| p.id != leaving)
            .map(|p| p.id.clone())
    }

    /// Shown in place of the rooms when there are none.
    fn empty(&self, state: &Snapshot, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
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

    fn login_actions(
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

    fn footer(&self, state: &Snapshot, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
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

/// The number next to a volume slider.
fn level(volume: u8, theme: &Theme) -> impl IntoElement {
    div()
        .w(px(26.))
        .text_xs()
        .text_right()
        .text_color(theme.muted)
        .child(volume.to_string())
}

fn icon(name: &str, color: Hsla) -> impl IntoElement {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(16.))
        .flex_none()
        .text_color(color)
}

fn icon_button(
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

fn button(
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

fn checkbox(checked: bool, theme: &Theme) -> impl IntoElement {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_stays_on_screen_under_the_icon() {
        let free = Bounds {
            origin: point(px(0.), px(25.)),
            size: size(px(1512.), px(900.)),
        };
        assert_eq!(centered(px(700.), WIDTH, free), px(526.));
        assert_eq!(centered(px(40.), WIDTH, free), MARGIN);
        assert_eq!(centered(px(1500.), WIDTH, free), px(1512.) - WIDTH - MARGIN);
    }
}
