//! Owns Sonos control and audio on a worker thread. The UI sends [`Command`]s and
//! renders [`Snapshot`]s, so it never blocks on the network.

mod rooms;
mod sign_in;
mod state;
mod streaming;
mod updates;

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, Sender, unbounded};
use roomferry_audio::{DriverInstall, Server, VirtualDevice};
use roomferry_sonos::{CloudBackend, LocalBackend, PendingLogin};

pub use self::state::{Command, Connection, Login, Snapshot, Streaming, Update, Via};
use self::streaming::Live;
use crate::{
    config::{Config, secrets},
    login::CallbackListener,
    update::Ready,
};

/// How soon after a volume change to read back what the rooms made of it.
const SETTLE: Duration = Duration::from_millis(400);

#[derive(Clone)]
pub struct Engine {
    commands: Sender<Command>,
    snapshot: Arc<Mutex<Snapshot>>,
}

impl Engine {
    /// Returns the engine and a channel that signals when the snapshot changed.
    pub fn start() -> (Self, async_channel::Receiver<()>) {
        let (commands, rx) = unbounded();
        let (changed, on_change) = async_channel::bounded(1);
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let engine = Self {
            commands: commands.clone(),
            snapshot: snapshot.clone(),
        };
        std::thread::Builder::new()
            .name("engine".into())
            .spawn(move || Worker::new(commands, snapshot, changed).run(&rx))
            .expect("spawn engine thread");
        (engine, on_change)
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.lock().unwrap().clone()
    }

    pub fn take_open_url(&self) -> Option<String> {
        self.snapshot.lock().unwrap().open_url.take()
    }

    /// Stop playback and restore the previous source, waiting briefly for Sonos.
    pub fn shutdown(&self) {
        let (tx, rx) = unbounded();
        self.send(Command::Shutdown(tx));
        let _ = rx.recv_timeout(Duration::from_secs(5));
    }
}

struct Worker {
    commands: Sender<Command>,
    shared: Arc<Mutex<Snapshot>>,
    changed: async_channel::Sender<()>,
    state: Snapshot,
    config: Config,
    local: LocalBackend,
    cloud: Option<CloudBackend>,
    via: Via,
    login: Option<(PendingLogin, CallbackListener)>,
    device: Option<VirtualDevice>,
    server: Option<Server>,
    live: Option<Live>,
    next_poll: Instant,
    next_local_try: Instant,
    update: Option<Ready>,
    checking_update: bool,
    next_update_check: Instant,
    popup_open: bool,
    last_used: Instant,
}

impl Worker {
    fn new(
        commands: Sender<Command>,
        shared: Arc<Mutex<Snapshot>>,
        changed: async_channel::Sender<()>,
    ) -> Self {
        let mut state = Snapshot::default();
        let config = Config::load().unwrap_or_else(|e| {
            state.notice = Some(format!("Settings file ignored: {e}"));
            Config::default()
        });
        state.mute_here = config.mute_here;
        state.auto_update = config.auto_update;
        Self {
            commands,
            shared,
            changed,
            state,
            local: LocalBackend::new(config.players.clone()),
            config,
            cloud: None,
            via: Via::Local,
            login: None,
            device: None,
            server: None,
            live: None,
            next_poll: Instant::now(),
            next_local_try: Instant::now(),
            update: None,
            checking_update: false,
            // Not right away: at sign-in the network may still be starting.
            next_update_check: Instant::now() + Duration::from_secs(10),
            popup_open: false,
            last_used: Instant::now(),
        }
    }

    fn run(mut self, commands: &Receiver<Command>) {
        if let Some(tokens) = self
            .config
            .sonos
            .is_complete()
            .then(secrets::load)
            .flatten()
        {
            self.use_cloud(tokens);
        }
        self.update_login_state();
        roomferry_audio::recover_mute();
        match VirtualDevice::create() {
            Ok(device) => self.device = Some(device),
            Err(e) => self.state.notice = Some(format!("Could not create the audio device: {e}")),
        }
        self.refresh_sources();
        loop {
            self.publish();
            let tick = if self.live.is_some() { 100 } else { 500 };
            let mut pending = match commands.recv_timeout(Duration::from_millis(tick)) {
                Ok(first) => vec![first],
                Err(_) => Vec::new(),
            };
            pending.extend(commands.try_iter());
            for command in coalesce(pending) {
                if let Command::Shutdown(done) = command {
                    self.stop();
                    self.device = None;
                    let _ = done.send(());
                    return;
                }
                self.handle(command);
                self.publish();
            }
            if Instant::now() >= self.next_poll {
                self.poll();
            }
            self.watch_stream();
            self.watch_update();
        }
    }

    fn publish(&mut self) {
        let mut shared = self.shared.lock().unwrap();
        if *shared != self.state {
            let unopened = shared.open_url.take();
            *shared = self.state.clone();
            shared.open_url = self.state.open_url.take().or(unopened);
            let _ = self.changed.try_send(());
        }
    }

    fn handle(&mut self, command: Command) {
        log::debug!("{command:?}");
        let result = match command {
            Command::Refresh => {
                self.refresh_sources();
                self.next_local_try = Instant::now();
                self.poll();
                Ok(())
            }
            Command::Select(player) => self.select(&player),
            Command::SetSource(id) => self.set_source(id),
            Command::Start => self.start_stream(),
            Command::Stop => {
                self.stop();
                self.poll();
                Ok(())
            }
            Command::Join { player, group } => self.join(&player, &group),
            Command::Leave { player } => self.leave(&player),
            Command::Volume { group, volume } => {
                if let Some(g) = self.state.groups.iter_mut().find(|g| g.id == group) {
                    g.volume = Some(volume);
                }
                self.next_poll = self.next_poll.min(Instant::now() + SETTLE);
                self.with_group(&group, |b, g| b.set_volume(g, volume))
            }
            Command::PlayerVolume { player, volume } => {
                let members = self.state.groups.iter_mut().flat_map(|g| &mut g.members);
                match members.into_iter().find(|p| p.id == player) {
                    Some(found) => {
                        found.volume = Some(volume);
                        let found = found.clone();
                        self.next_poll = self.next_poll.min(Instant::now() + SETTLE);
                        self.backend()
                            .set_player_volume(&found, volume)
                            .map_err(text)
                    }
                    None => Err("That room is no longer available.".into()),
                }
            }
            Command::Mute { group, muted } => {
                if let Some(g) = self.state.groups.iter_mut().find(|g| g.id == group) {
                    g.muted = muted;
                }
                self.with_group(&group, |b, g| b.set_muted(g, muted))
            }
            Command::RouteSystemAudio => match &self.state.source {
                Some(source) => roomferry_audio::route_system_audio(source).map_err(text),
                None => Ok(()),
            },
            Command::InstallDriver => {
                // Waits for a password prompt, so keep it off this thread.
                let commands = self.commands.clone();
                std::thread::spawn(move || {
                    let result = roomferry_audio::install_driver().map_err(text);
                    let _ = commands.send(Command::DriverInstalled(result));
                });
                Ok(())
            }
            Command::DriverInstalled(Ok(installed)) => {
                match installed {
                    DriverInstall::Ready => {
                        // coreaudiod restarts to load the driver.
                        std::thread::sleep(Duration::from_secs(2));
                        self.refresh_sources();
                    }
                    DriverInstall::NeedsRestart => {
                        self.refresh_sources();
                        self.state.notice =
                            Some("Restart Windows to finish installing VB-Cable.".into());
                    }
                    DriverInstall::NotAvailable => {
                        self.state.open_url = Some(roomferry_audio::setup_url().into());
                    }
                }
                Ok(())
            }
            Command::SetMuteHere(mute) => {
                self.config.mute_here = mute;
                self.state.mute_here = mute;
                Config::update(|c| c.mute_here = mute);
                if let Some(live) = &mut self.live {
                    live.stream.set_mute_here(mute);
                }
                Ok(())
            }
            Command::DriverInstalled(Err(e)) => Err(format!("Driver not installed: {e}")),
            Command::SignIn => self.sign_in(),
            Command::FinishSignIn(address) => self.finish_sign_in(&address),
            Command::CancelSignIn => {
                self.login = None;
                self.update_login_state();
                Ok(())
            }
            Command::SignOut => {
                if self.via == Via::Cloud {
                    self.stop();
                }
                secrets::clear();
                self.cloud = None;
                self.via = Via::Local;
                self.update_login_state();
                self.poll();
                Ok(())
            }
            Command::DismissNotice => {
                self.state.notice = None;
                Ok(())
            }
            Command::PopupOpen(open) => {
                self.popup_open = open;
                self.last_used = Instant::now();
                if !open && self.state.update == Update::UpToDate {
                    self.state.update = Update::None;
                }
                Ok(())
            }
            Command::ToggleAutoUpdate => {
                let on = !self.config.auto_update;
                self.config.auto_update = on;
                self.state.auto_update = on;
                Config::update(|c| c.auto_update = on);
                Ok(())
            }
            Command::CheckForUpdate => {
                if self.state.update != Update::Installing {
                    self.state.update = Update::Checking;
                }
                self.check_for_update();
                Ok(())
            }
            Command::UpdateChecked(result) => self.update_checked(result),
            Command::InstallUpdate => {
                self.install_update(true);
                Ok(())
            }
            Command::UpdateFailed(e) => {
                self.show_ready_update();
                Err(format!("Update not installed: {e}"))
            }
            Command::Shutdown(_) => unreachable!("handled by the loop"),
        };
        if let Err(message) = result {
            log::warn!("{message}");
            self.state.notice = Some(message);
        }
    }
}

/// Errors as a sentence for the UI.
fn text(e: impl std::fmt::Display) -> String {
    let mut s = format!("{e:#}");
    if let Some(first) = s.get(..1) {
        s = first.to_uppercase() + &s[1..];
    }
    s
}

/// Dragging a slider sends many volumes; only the last one per slider matters.
fn coalesce(commands: Vec<Command>) -> Vec<Command> {
    let slider = |command: &Command| match command {
        Command::Volume { group, .. } => Some((false, group.clone())),
        Command::PlayerVolume { player, .. } => Some((true, player.clone())),
        _ => None,
    };
    let mut out: Vec<Command> = Vec::with_capacity(commands.len());
    for command in commands {
        let held = slider(&command);
        if held.is_some() && out.last().and_then(slider) == held {
            out.pop();
        }
        out.push(command);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use roomferry_sonos::mock::MockHousehold;

    use super::*;

    fn wait(engine: &Engine, what: &str, check: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let begin = Instant::now();
        loop {
            let state = engine.snapshot();
            if check(&state) {
                return state;
            }
            assert!(
                begin.elapsed() < Duration::from_secs(12),
                "timed out: {what}\n{state:#?}"
            );
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn id(state: &Snapshot, room: &str) -> String {
        let mut players = state.groups.iter().flat_map(|g| &g.members);
        players.find(|p| p.name == room).unwrap().id.clone()
    }

    /// Needs a virtual audio device: `cargo test -p roomferry -- --ignored`.
    #[test]
    #[ignore = "captures from a real audio device"]
    fn streams_follow_regrouping_and_stop_cleanly() {
        let house = MockHousehold::start(&["A", "B", "C"]).unwrap();
        let config =
            std::env::temp_dir().join(format!("roomferry-test-{}.json", std::process::id()));
        // SAFETY: set before the engine thread starts; this is the only test using them.
        unsafe {
            std::env::set_var("ROOMFERRY_PLAYERS", house.hosts().join(","));
            std::env::set_var("ROOMFERRY_CONFIG", &config);
        }
        let (engine, _changes) = Engine::start();
        let state = wait(&engine, "discovery", |s| {
            s.groups.len() == 3 && s.source.is_some()
        });
        let (a, b) = (id(&state, "A"), id(&state, "B"));
        let before = house.uri("A");

        engine.send(Command::Select(a.clone()));
        let group = state
            .groups
            .iter()
            .find(|g| g.coordinator == a)
            .unwrap()
            .id
            .clone();
        engine.send(Command::Join {
            player: b.clone(),
            group,
        });
        wait(&engine, "grouping", |s| s.groups.len() == 2);

        engine.send(Command::Start);
        wait(&engine, "streaming", |s| s.streaming == Streaming::Live);
        std::thread::sleep(Duration::from_millis(500));
        assert!(house.received.load(Ordering::Relaxed) > 20_000);

        // The room we stream to leaves; the audio must carry on in the other one.
        engine.send(Command::Leave { player: a.clone() });
        let state = wait(&engine, "ungrouping", |s| s.groups.len() == 3);
        assert_eq!(state.selected.as_deref(), Some(b.as_str()));
        let received = house.received.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(500));
        assert!(house.received.load(Ordering::Relaxed) > received);

        engine.send(Command::Stop);
        wait(&engine, "stopping", |s| s.streaming == Streaming::Off);

        // A single room gets its old source back.
        engine.send(Command::Select(a));
        let old = house.uri("A");
        engine.send(Command::Start);
        wait(&engine, "second stream", |s| s.streaming == Streaming::Live);
        assert_ne!(house.uri("A"), old);
        engine.shutdown();
        assert!(!house.uri("A").contains("roomferry.wav"), "was {before}");
        let _ = std::fs::remove_file(config);
    }
}
