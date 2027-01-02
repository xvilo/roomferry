#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod config;
mod engine;
mod login;
mod single_instance;
mod tray;
mod ui;
#[cfg_attr(feature = "app-store", path = "update/store.rs")]
mod update;

#[cfg(all(feature = "app-store", not(target_os = "macos")))]
compile_error!("the app-store feature is for macOS only");

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use engine::Engine;
use gpui::{AnyWindowHandle, App, AppContext, AsyncApp, QuitMode};
use single_instance::Request;
use tray::{Tray, TrayAction};

struct Shell {
    engine: Engine,
    popup: Option<AnyWindowHandle>,
    closed_at: Option<Instant>,
    /// Where the tray icon is, for placing the pop-up.
    anchor: Box<dyn Fn() -> Option<gpui::Pixels>>,
}

fn main() {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,roomferry=info"),
    )
    .init();
    // The installer uses this before it replaces or removes the exe.
    if std::env::args().any(|a| a == "--quit") {
        single_instance::quit_running();
        return;
    }
    // Used when starting with Windows: only the tray icon, no pop-up.
    let background = std::env::args().any(|a| a == "--background");
    let (actions, on_action) = async_channel::unbounded();
    let relay = actions.clone();
    let request = (!background).then_some(Request::Open);
    if !single_instance::claim(request, move |request| {
        let _ = relay.try_send(match request {
            Request::Open => TrayAction::Open,
            Request::Quit => TrayAction::Quit,
        });
    }) {
        log::info!("already running");
        return;
    }
    gpui_platform::application()
        .with_assets(assets::Assets)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            let (engine, on_change) = Engine::start();
            let mut tray = Tray::new(cx, actions)
                .inspect_err(|e| log::error!("no tray icon: {e}"))
                .ok();
            let has_tray = tray.is_some();
            let state = cx.new(|_| engine.snapshot());
            let shell = Rc::new(RefCell::new(Shell {
                engine: engine.clone(),
                popup: None,
                closed_at: None,
                anchor: match &tray {
                    Some(tray) => Box::new(tray.anchor()),
                    None => Box::new(|| None),
                },
            }));

            // Engine to UI.
            let model = state.clone();
            cx.spawn(async move |cx: &mut AsyncApp| {
                while on_change.recv().await.is_ok() {
                    cx.update(|cx| {
                        if let Some(url) = engine.take_open_url() {
                            cx.open_url(&url);
                        }
                        let snapshot = engine.snapshot();
                        if let Some(tray) = &mut tray {
                            tray.update(&snapshot);
                        }
                        model.update(cx, |state, cx| {
                            *state = snapshot;
                            cx.notify();
                        });
                    });
                }
            })
            .detach();

            // Tray to UI. Open once at launch so the app is easy to find.
            let first = (!background || !has_tray).then_some(TrayAction::Open);
            cx.spawn(async move |cx: &mut AsyncApp| {
                let mut next = first;
                loop {
                    let action = match next.take() {
                        Some(action) => action,
                        None => match on_action.recv().await {
                            Ok(action) => action,
                            Err(_) => return,
                        },
                    };
                    match action {
                        TrayAction::Quit => {
                            let engine = shell.borrow().engine.clone();
                            cx.background_executor()
                                .spawn(async move { engine.shutdown() })
                                .await;
                            cx.update(|cx| cx.quit());
                            return;
                        }
                        TrayAction::ToggleAutoUpdate => {
                            let engine = &shell.borrow().engine;
                            engine.send(engine::Command::ToggleAutoUpdate);
                        }
                        TrayAction::CheckForUpdate => {
                            // The pop-up shows the outcome.
                            toggle(&shell, &state, true, cx).await;
                            let engine = &shell.borrow().engine;
                            engine.send(engine::Command::CheckForUpdate);
                        }
                        TrayAction::Toggle | TrayAction::Open => {
                            toggle(&shell, &state, matches!(action, TrayAction::Open), cx).await;
                        }
                    }
                }
            })
            .detach();
        });
}

async fn toggle(
    shell: &Rc<RefCell<Shell>>,
    state: &gpui::Entity<engine::Snapshot>,
    keep_open: bool,
    cx: &mut AsyncApp,
) {
    let popup = shell.borrow().popup;
    if let Some(popup) = popup {
        if keep_open {
            let _ = popup.update(cx, |_, window, _| window.activate_window());
        } else {
            let _ = popup.update(cx, |_, window, _| window.remove_window());
        }
        return;
    }
    // Clicking the tray icon first deactivates, and so closes, an open pop-up.
    let just_closed = shell
        .borrow()
        .closed_at
        .is_some_and(|t| t.elapsed() < Duration::from_millis(300));
    if just_closed && !keep_open {
        return;
    }
    let engine = shell.borrow().engine.clone();
    engine.send(engine::Command::Refresh);
    let on_close = shell.clone();
    let anchor = (shell.borrow().anchor)();
    let opened = ui::open_popup(engine, state.clone(), anchor, cx, move || {
        let mut shell = on_close.borrow_mut();
        shell.popup = None;
        shell.closed_at = Some(Instant::now());
        shell.engine.send(engine::Command::PopupOpen(false));
    })
    .await;
    match opened {
        Ok(handle) => {
            let mut shell = shell.borrow_mut();
            shell.popup = Some(handle);
            shell.engine.send(engine::Command::PopupOpen(true));
        }
        Err(e) => log::error!("could not open the window: {e}"),
    }
}
