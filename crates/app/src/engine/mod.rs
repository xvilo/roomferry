//! Owns Sonos control and audio on a worker thread. The UI sends [`Command`]s and
//! renders [`Snapshot`]s, so it never blocks on the network.

mod rooms;
mod sign_in;
mod state;
mod streaming;
mod updates;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, Sender, unbounded};
use roomferry_audio::{Server, VirtualDevice};
use roomferry_sonos::{CloudBackend, LocalBackend, PendingLogin};

pub use self::state::{Command, Connection, Login, Snapshot, Streaming, Tone, Update, Via};
use self::streaming::Live;
use crate::{
    autostart,
    config::{self, Config, secrets},
    login::CallbackListener,
    update::Ready,
};

#[derive(Clone)]
pub struct Engine {
    commands: Sender<Command>,
    snapshot: Arc<Mutex<Snapshot>>,
}

impl Engine {
    /// Returns the engine and a channel that signals when the snapshot changed.
    pub fn start() -> (Self, async_channel::Receiver<()>) {
        Self::start_with(config::path())
    }

    /// `settings` is the file to read the settings from and keep them in.
    fn start_with(settings: PathBuf) -> (Self, async_channel::Receiver<()>) {
        let (commands, rx) = unbounded();
        let (changed, on_change) = async_channel::bounded(1);
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let engine = Self {
            commands: commands.clone(),
            snapshot: snapshot.clone(),
        };
        std::thread::Builder::new()
            .name("engine".into())
            .spawn(move || Worker::new(commands, snapshot, changed, settings).run(&rx))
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
    /// The file `config` came from.
    settings: PathBuf,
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
        settings: PathBuf,
    ) -> Self {
        let mut state = Snapshot::default();
        let config = Config::load(&settings).unwrap_or_else(|e| {
            state.notice = Some(format!("Settings file ignored: {e}"));
            Config::default()
        });
        state.mute_here = config.mute_here;
        state.auto_update = config.auto_update;
        state.start_at_login = autostart::enabled();
        Self {
            commands,
            shared,
            changed,
            state,
            local: LocalBackend::new(config.players.clone()),
            config,
            settings,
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
        if let Some(tokens) = secrets::load() {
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
            Command::Refresh => self.refresh(),
            Command::Select(player) => self.select(&player),
            Command::SetSource(id) => self.set_source(id),
            Command::Start => self.start_stream(),
            Command::Stop => self.stop_and_poll(),
            Command::Join { player, group } => self.join(&player, &group),
            Command::Leave { player } => self.leave(&player),
            Command::Volume { group, volume } => self.set_volume(&group, volume),
            Command::PlayerVolume { player, volume } => self.set_player_volume(&player, volume),
            Command::Mute { group, muted } => self.set_muted(&group, muted),
            Command::RouteSystemAudio => self.route_system_audio(),
            Command::InstallDriver => self.install_driver(),
            Command::DriverInstalled(result) => self.driver_installed(result),
            Command::SetMuteHere(mute) => self.set_mute_here(mute),
            Command::SignIn => self.sign_in(),
            Command::FinishSignIn(address) => self.finish_sign_in(&address),
            Command::CancelSignIn => self.cancel_sign_in(),
            Command::SignOut => self.sign_out(),
            Command::DismissNotice => self.dismiss_notice(),
            Command::PopupOpen(open) => self.popup_opened(open),
            Command::ToggleAutoUpdate => self.toggle_auto_update(),
            Command::SetStartAtLogin(on) => self.set_start_at_login(on),
            Command::CheckForUpdate => self.ask_for_update(),
            Command::UpdateChecked(result) => self.update_checked(result),
            Command::InstallUpdate => self.install_update(true),
            Command::UpdateFailed(e) => self.update_failed(&e),
            Command::Shutdown(_) => unreachable!("handled by the loop"),
        };
        if let Err(message) = result {
            log::warn!("{message}");
            self.state.notice = Some(message);
        }
    }

    /// Changes a setting for this run and in the settings file.
    fn remember(&mut self, change: impl Fn(&mut Config)) {
        change(&mut self.config);
        Config::update(&self.settings, change);
    }

    fn set_start_at_login(&mut self, on: bool) -> Handled {
        autostart::set(on).map_err(|e| format!("Could not change starting at sign-in: {e}"))?;
        self.state.start_at_login = on;
        Ok(())
    }

    fn refresh(&mut self) -> Handled {
        self.refresh_sources();
        self.next_local_try = Instant::now();
        self.poll();
        Ok(())
    }

    fn dismiss_notice(&mut self) -> Handled {
        self.state.notice = None;
        Ok(())
    }

    fn popup_opened(&mut self, open: bool) -> Handled {
        self.popup_open = open;
        self.last_used = Instant::now();
        if !open && self.state.update == Update::UpToDate {
            self.state.update = Update::None;
        }
        Ok(())
    }
}

/// What handling a command gives: nothing, or a sentence to show the user.
type Handled = Result<(), String>;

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
pub(crate) mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use roomferry_sonos::{Backend, Group, mock::MockHousehold};

    use super::*;

    /// A pretend Sonos system with an engine that controls it.
    pub struct Household {
        pub house: MockHousehold,
        pub engine: Engine,
        settings: PathBuf,
    }

    impl Household {
        pub fn start(rooms: &[&str]) -> Self {
            static STARTED: AtomicU32 = AtomicU32::new(0);
            let house = MockHousehold::start(rooms).unwrap();
            let settings = std::env::temp_dir().join(format!(
                "roomferry-test-{}-{}.json",
                std::process::id(),
                STARTED.fetch_add(1, Ordering::Relaxed)
            ));
            let config = Config {
                players: house.hosts(),
                ..Config::default()
            };
            std::fs::write(&settings, serde_json::to_vec(&config).unwrap()).unwrap();
            let (engine, _changes) = Engine::start_with(settings.clone());
            let household = Self {
                house,
                engine,
                settings,
            };
            household.wait("discovery", |s| s.groups.len() == rooms.len());
            household
        }

        pub fn wait(&self, what: &str, check: impl Fn(&Snapshot) -> bool) -> Snapshot {
            wait(&self.engine, what, check)
        }

        pub fn send(&self, command: Command) {
            self.engine.send(command);
        }

        /// What the players themselves report, without going through the engine.
        pub fn on_sonos(&self) -> Vec<Group> {
            LocalBackend::new(self.house.hosts()).groups().unwrap()
        }
    }

    impl Drop for Household {
        fn drop(&mut self) {
            self.engine.shutdown();
            let _ = std::fs::remove_file(&self.settings);
        }
    }

    pub fn wait(engine: &Engine, what: &str, check: impl Fn(&Snapshot) -> bool) -> Snapshot {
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

    pub fn id(state: &Snapshot, room: &str) -> String {
        let mut players = state.groups.iter().flat_map(|g| &g.members);
        players.find(|p| p.name == room).unwrap().id.clone()
    }

    pub fn group_of(state: &Snapshot, room: &str) -> Group {
        let group = state
            .groups
            .iter()
            .find(|g| g.members.iter().any(|p| p.name == room));
        group.unwrap().clone()
    }

    #[test]
    fn a_dragged_slider_sends_only_where_it_ended() {
        let volume = |group: &str, volume| Command::Volume {
            group: group.into(),
            volume,
        };
        let room = |volume| Command::PlayerVolume {
            player: "A".into(),
            volume,
        };
        let sent = vec![
            volume("A", 1),
            volume("A", 2),
            room(3),
            room(4),
            volume("B", 5),
            Command::Stop,
            volume("B", 6),
        ];
        let kept: Vec<String> = coalesce(sent).iter().map(|c| format!("{c:?}")).collect();
        let expected = [
            volume("A", 2),
            room(4),
            volume("B", 5),
            Command::Stop,
            volume("B", 6),
        ];
        assert_eq!(kept, expected.map(|c| format!("{c:?}")));
    }

    /// Needs a virtual audio device: `cargo test -p roomferry -- --ignored`.
    #[test]
    #[ignore = "captures from a real audio device"]
    fn streams_follow_regrouping_and_stop_cleanly() {
        let Household { house, engine, .. } = &Household::start(&["A", "B", "C"]);
        let state = wait(engine, "a source", |s| s.source.is_some());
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
        wait(engine, "grouping", |s| s.groups.len() == 2);

        engine.send(Command::Start);
        wait(engine, "streaming", |s| s.streaming == Streaming::Live);
        std::thread::sleep(Duration::from_millis(500));
        assert!(house.received.load(Ordering::Relaxed) > 20_000);

        // The room we stream to leaves; the audio must carry on in the other one.
        engine.send(Command::Leave { player: a.clone() });
        let state = wait(engine, "ungrouping", |s| s.groups.len() == 3);
        assert_eq!(state.selected.as_deref(), Some(b.as_str()));
        let received = house.received.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(500));
        assert!(house.received.load(Ordering::Relaxed) > received);

        engine.send(Command::Stop);
        wait(engine, "stopping", |s| s.streaming == Streaming::Off);

        // A single room gets its old source back.
        engine.send(Command::Select(a));
        let old = house.uri("A");
        engine.send(Command::Start);
        wait(engine, "second stream", |s| s.streaming == Streaming::Live);
        assert_ne!(house.uri("A"), old);
        engine.shutdown();
        assert!(!house.uri("A").contains("roomferry.wav"), "was {before}");
    }
}
