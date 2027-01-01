//! Where the pop-up window goes and what kind of window it is.

#[cfg(windows)]
use gpui::Window;
use gpui::{
    App, Bounds, Pixels, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
    point, px, size,
};

pub(super) const WIDTH: Pixels = px(348.);
pub(super) const HEIGHT: Pixels = px(540.);
pub(super) const MARGIN: Pixels = px(12.);

#[cfg(windows)]
pub(super) fn win32_handle(window: &Window) -> Option<isize> {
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
pub(super) fn settle_on_primary(hwnd: isize) {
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
pub(super) fn window_kinds() -> Vec<WindowKind> {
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
pub(super) fn centered(center: Pixels, width: Pixels, free: Bounds<Pixels>) -> Pixels {
    (center - width / 2.)
        .min(free.right() - width - MARGIN)
        .max(free.left() + MARGIN)
}

pub(super) fn window_options(kind: WindowKind, anchor: Option<Pixels>, cx: &App) -> WindowOptions {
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
