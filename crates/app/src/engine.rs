//! Owns Sonos control and audio on a worker thread. The UI sends [`Command`]s and
//! renders [`Snapshot`]s, so it never blocks on the network.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, Sender, unbounded};
use roomferry_audio::{DriverInstall, Server, Source, Stream, VirtualDevice, prefer};
use roomferry_sonos::{
    Backend, CloudBackend, Error, Group, LocalBackend, PendingLogin, PlayState, Tokens,
};

use crate::{
    config::{Config, secrets},
    login::CallbackListener,
    update::{self, Ready, Version},
};

const TITLE: &str = "RoomFerry";
/// How long players get to open the stream before we call it a problem.
const GRACE: Duration = Duration::from_secs(8);
/// How long the app must be unused before it updates by itself.
const IDLE: Duration = Duration::from_secs(60);
/// How soon after a volume change to read back what the rooms made of it.
const SETTLE: Duration = Duration::from_millis(400);

#[derive(Debug)]
pub enum Command {
    Refresh,
    /// Use the group containing this player as the output.
    Select(String),
    SetSource(String),
    Start,
    Stop,
    Join {
        player: String,
        group: String,
    },
    Leave {
        player: String,
    },
    Volume {
        group: String,
        volume: u8,
    },
    /// One room of a group.
    PlayerVolume {
        player: String,
        volume: u8,
    },
    Mute {
        group: String,
        muted: bool,
    },
    RouteSystemAudio,
    /// Install the bundled audio driver, or open the page of one.
    InstallDriver,
    DriverInstalled(Result<DriverInstall, String>),
    /// Silence this computer while streaming.
    SetMuteHere(bool),
    SignIn,
    FinishSignIn(String),
    CancelSignIn,
    SignOut,
    DismissNotice,
    PopupOpen(bool),
    ToggleAutoUpdate,
    CheckForUpdate,
    UpdateChecked(Result<Option<Ready>, String>),
    InstallUpdate,
    /// The installer gave up without closing this app.
    UpdateFailed(String),
    Shutdown(Sender<()>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Local,
    Cloud,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Connection {
    #[default]
    Searching,
    Connected(Via),
    NoPlayers,
    LoginRequired,
    Failed(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Login {
    /// No developer credentials in the settings file.
    #[default]
    NotConfigured,
    SignedOut,
    WaitingForBrowser,
    SignedIn,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Streaming {
    #[default]
    Off,
    /// Sonos was told to play but has not fetched audio yet.
    Connecting,
    Live,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Update {
    #[default]
    None,
    /// Because the user asked; automatic checks are silent.
    Checking,
    UpToDate,
    /// Downloaded and verified.
    Ready(String),
    Installing,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub connection: Connection,
    pub groups: Vec<Group>,
    /// Coordinator of the selected group.
    pub selected: Option<String>,
    pub sources: Vec<Source>,
    pub source: Option<Source>,
    /// Id of the output the system plays to.
    pub default_output: Option<String>,
    pub mute_here: bool,
    pub streaming: Streaming,
    pub level: f32,
    pub login: Login,
    pub notice: Option<String>,
    pub update: Update,
    pub auto_update: bool,
    /// Set once when a page should be opened in the browser.
    pub open_url: Option<String>,
}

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

struct Live {
    stream: Stream,
    /// Coordinator of the group we play on.
    room: String,
    url: String,
    since: Instant,
    /// Consecutive polls in which the group had another source loaded.
    replaced: u8,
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

    // Sonos state

    fn backend(&mut self) -> &mut dyn Backend {
        match (&mut self.cloud, self.via) {
            (Some(cloud), Via::Cloud) => cloud,
            _ => &mut self.local,
        }
    }

    fn fetch_groups(&mut self) -> Result<Vec<Group>, Error> {
        // Local control is faster and private, so prefer it and keep checking for it.
        let try_local = self.via == Via::Local || Instant::now() >= self.next_local_try;
        let mut local_error = None;
        if try_local && !(self.via == Via::Cloud && self.live.is_some()) {
            self.next_local_try = Instant::now() + Duration::from_secs(60);
            match self.local.groups() {
                Ok(groups) => {
                    self.via = Via::Local;
                    return Ok(groups);
                }
                Err(e) => local_error = Some(e),
            }
        }
        let Some(cloud) = &mut self.cloud else {
            return Err(local_error.unwrap_or(Error::NoPlayers));
        };
        match cloud.groups() {
            Ok(groups) => {
                self.via = Via::Cloud;
                Ok(groups)
            }
            Err(Error::LoginRequired) => {
                secrets::clear();
                self.cloud = None;
                self.via = Via::Local;
                self.update_login_state();
                Err(Error::LoginRequired)
            }
            Err(e) => Err(e),
        }
    }

    fn poll(&mut self) {
        let result = self.fetch_groups();
        let mut interval = if self.via == Via::Cloud { 10 } else { 3 };
        match result {
            Ok(groups) => {
                self.state.connection = Connection::Connected(self.via);
                self.state.groups = groups;
                self.keep_selection();
            }
            Err(e) => {
                interval = 8;
                log::warn!("poll: {e}");
                self.state.connection = match e {
                    Error::NoPlayers => Connection::NoPlayers,
                    Error::LoginRequired => Connection::LoginRequired,
                    e => Connection::Failed(e.to_string()),
                };
                // Keep the list through a hiccup while audio is running.
                if self.live.is_none() {
                    self.state.groups.clear();
                    self.state.selected = None;
                }
            }
        }
        self.check_still_ours();
        self.state.default_output = roomferry_audio::default_output();
        self.next_poll = Instant::now() + Duration::from_secs(interval);
    }

    fn keep_selection(&mut self) {
        let wanted = self
            .live
            .as_ref()
            .map(|l| &l.room)
            .or(self.state.selected.as_ref())
            .or(self.config.room.as_ref());
        let group = wanted
            .and_then(|id| self.state.groups.iter().find(|g| g.contains(id)))
            .or(self.state.groups.first());
        self.state.selected = group.map(|g| g.coordinator.clone());
    }

    fn group_with(&self, player: &str) -> Option<Group> {
        self.state
            .groups
            .iter()
            .find(|g| g.contains(player))
            .cloned()
    }

    fn with_group(
        &mut self,
        id: &str,
        f: impl FnOnce(&mut dyn Backend, &Group) -> roomferry_sonos::Result<()>,
    ) -> Result<(), String> {
        let group = self.state.groups.iter().find(|g| g.id == id).cloned();
        let group = group.ok_or("That group just changed; try again.")?;
        f(self.backend(), &group).map_err(text)
    }

    fn select(&mut self, player: &str) -> Result<(), String> {
        let group = self
            .group_with(player)
            .ok_or("That room is no longer available.")?;
        let moved = self
            .live
            .as_ref()
            .is_some_and(|l| l.room != group.coordinator);
        self.state.selected = Some(group.coordinator.clone());
        self.config.room = self.state.selected.clone();
        let room = self.config.room.clone();
        Config::update(|c| c.room = room);
        if moved {
            self.stop();
            self.start_stream()?;
        }
        Ok(())
    }

    fn join(&mut self, player: &str, group: &str) -> Result<(), String> {
        let from = self
            .group_with(player)
            .ok_or("That room is no longer available.")?;
        let to = self.state.groups.iter().find(|g| g.id == group).cloned();
        let to = to.ok_or("That group just changed; try again.")?;
        if from.id == to.id {
            return Ok(());
        }
        let moving = from
            .members
            .iter()
            .find(|p| p.id == player)
            .unwrap()
            .clone();
        // Moving the only room we play on: the other group's music wins.
        if from.members.len() == 1 && self.live.as_ref().is_some_and(|l| l.room == player) {
            self.stop();
            self.state.selected = Some(to.coordinator.clone());
        }
        let result = self.backend().join(&moving, &from, &to).map_err(text);
        self.after_regroup(&from, player);
        result
    }

    fn leave(&mut self, player: &str) -> Result<(), String> {
        let from = self
            .group_with(player)
            .ok_or("That room is no longer available.")?;
        if from.members.len() < 2 {
            return Ok(());
        }
        let leaving = from
            .members
            .iter()
            .find(|p| p.id == player)
            .unwrap()
            .clone();
        let result = self.backend().leave(&leaving, &from).map_err(text);
        self.after_regroup(&from, player);
        result
    }

    /// Follow the audio if its coordinator just left the group.
    fn after_regroup(&mut self, from: &Group, moved: &str) {
        // Players need a moment before the topology they report is up to date.
        std::thread::sleep(Duration::from_millis(400));
        if from.coordinator == moved
            && let Some(heir) = from.members.iter().find(|p| p.id != moved)
        {
            if let Some(live) = self.live.as_mut().filter(|l| l.room == moved) {
                live.room = heir.id.clone();
            }
            if self.state.selected.as_deref() == Some(moved) {
                self.state.selected = Some(heir.id.clone());
            }
        }
        self.poll();
    }

    // Audio

    fn refresh_sources(&mut self) {
        match roomferry_audio::sources() {
            Ok(sources) => {
                self.state.source = prefer(&sources, self.config.source.as_deref()).cloned();
                self.state.sources = sources;
            }
            Err(e) => self.state.notice = Some(format!("Could not list audio devices: {e}")),
        }
    }

    fn set_source(&mut self, id: String) -> Result<(), String> {
        self.config.source = Some(id.clone());
        Config::update(|c| c.source = Some(id));
        self.refresh_sources();
        if self.live.is_some() {
            self.stop();
            self.start_stream()?;
        }
        Ok(())
    }

    fn start_stream(&mut self) -> Result<(), String> {
        if self.live.is_some() {
            return Ok(());
        }
        self.state.notice = None;
        let source = self
            .state
            .source
            .clone()
            .ok_or("Choose an audio device first.")?;
        let selected = self.state.selected.clone().ok_or("Choose a room first.")?;
        let group = self
            .group_with(&selected)
            .ok_or("That room is no longer available.")?;
        if self.server.is_none() {
            let preroll = Duration::from_millis(self.config.buffer_ms.min(5000));
            self.server = Some(Server::start(preroll).map_err(text)?);
        }
        let server = self.server.as_ref().unwrap();
        let ip = group
            .coordinator()
            .and_then(|p| p.ip.as_ref()?.parse().ok());
        let url = server.url_for(ip).map_err(text)?;
        let stream = Stream::start(&source, server, self.config.mute_here).map_err(text)?;
        self.state.streaming = Streaming::Connecting;
        self.publish();
        if let Err(e) = self.backend().play_stream(&group, &url, TITLE) {
            self.state.streaming = Streaming::Off;
            return Err(text(e));
        }
        self.live = Some(Live {
            stream,
            room: group.coordinator,
            url,
            since: Instant::now(),
            replaced: 0,
        });
        self.next_poll = Instant::now() + Duration::from_secs(1);
        Ok(())
    }

    fn stop(&mut self) {
        let Some(live) = self.live.take() else { return };
        if let Some(group) = self.group_with(&live.room)
            && let Err(e) = self.backend().stop_stream(&group, &live.url)
        {
            log::warn!("stop: {e}");
        }
        self.end_stream();
    }

    fn end_stream(&mut self) {
        self.live = None;
        self.state.streaming = Streaming::Off;
        self.state.level = 0.0;
    }

    /// Someone may pick other music in the Sonos app; let go when that happens.
    fn check_still_ours(&mut self) {
        let Some(live) = &self.live else { return };
        let (room, url) = (live.room.clone(), live.url.clone());
        if live.since.elapsed() < Duration::from_secs(3) {
            return;
        }
        let Some(group) = self.group_with(&room) else {
            return;
        };
        let ours = self.backend().is_current(&group, &url);
        let Some(live) = &mut self.live else { return };
        match ours {
            Ok(Some(false)) => live.replaced += 1,
            Ok(_) => live.replaced = 0,
            Err(e) => log::warn!("status: {e}"),
        }
        if live.replaced >= 2 {
            self.state.notice = Some(format!("{} switched to another source.", group.name()));
            self.end_stream();
        }
    }

    fn watch_stream(&mut self) {
        let capturing = self.live.as_mut().is_some_and(|l| l.stream.keep_alive());
        let (Some(live), Some(server)) = (&self.live, &self.server) else {
            return;
        };
        // Quantised so that tiny changes don't redraw the window.
        self.state.level = (live.stream.take_level().sqrt() * 50.0).round() / 50.0;
        if !capturing {
            self.stop();
            self.refresh_sources();
            self.state.notice = Some("The audio device stopped working. Start again.".into());
            return;
        }
        if server.connected() > 0 {
            self.state.streaming = Streaming::Live;
        } else {
            let was_live = self.state.streaming == Streaming::Live;
            self.state.streaming = Streaming::Connecting;
            if !was_live && live.since.elapsed() > GRACE {
                let port = server.port();
                let paused = self.group_with(&live.room).is_some_and(|g| {
                    g.state == PlayState::Idle && live.since.elapsed() > GRACE * 4
                });
                self.state.notice = Some(if paused {
                    "Playback was stopped on Sonos.".into()
                } else {
                    format!(
                        "Sonos can't reach this computer. Allow RoomFerry in your firewall (TCP port {port})."
                    )
                });
                if paused {
                    self.stop();
                }
                return;
            }
        }
        if server.take_ran_out() {
            let (room, url) = (live.room.clone(), live.url.clone());
            if let Some(group) = self.group_with(&room)
                && let Err(e) = self.backend().play_stream(&group, &url, TITLE)
            {
                self.state.notice = Some(text(e));
            }
        }
    }

    // Updates

    fn watch_update(&mut self) {
        if !self.config.auto_update || !update::supported() {
            return;
        }
        if Instant::now() >= self.next_update_check {
            self.check_for_update();
        }
        let unused = self.live.is_none()
            && self.login.is_none()
            && !self.popup_open
            && self.last_used.elapsed() > IDLE;
        let version = self.update.as_ref().map(|u| u.version.to_string());
        if unused
            && matches!(self.state.update, Update::Ready(_))
            && self.config.update_tried != version
        {
            self.config.update_tried = version.clone();
            Config::update(|c| c.update_tried = version);
            self.install_update(false);
        }
    }

    /// Newer than both this app and an update that is already waiting.
    fn check_for_update(&mut self) {
        self.next_update_check = Instant::now() + Duration::from_secs(24 * 3600);
        if self.checking_update || self.state.update == Update::Installing {
            return;
        }
        self.checking_update = true;
        let known = self.update.as_ref().map(|u| u.version);
        let than = known.unwrap_or_else(Version::current);
        let commands = self.commands.clone();
        std::thread::spawn(move || {
            let _ = commands.send(Command::UpdateChecked(update::fetch(than).map_err(text)));
        });
    }

    fn update_checked(&mut self, result: Result<Option<Ready>, String>) -> Result<(), String> {
        self.checking_update = false;
        if self.state.update == Update::Installing {
            return Ok(());
        }
        // Only a check the user asked for reports that there is nothing new, or why it failed.
        let asked = self.state.update == Update::Checking;
        let failed = match result {
            Ok(Some(ready)) => {
                self.update = Some(ready);
                None
            }
            Ok(None) => None,
            Err(e) => {
                self.next_update_check = Instant::now() + Duration::from_secs(3600);
                log::warn!("update check: {e}");
                Some(format!("Could not check for updates: {e}"))
            }
        };
        self.show_ready_update();
        match failed {
            Some(e) if asked => return Err(e),
            None if asked && self.update.is_none() => self.state.update = Update::UpToDate,
            _ => {}
        }
        Ok(())
    }

    fn show_ready_update(&mut self) {
        self.state.update = match &self.update {
            Some(ready) => Update::Ready(ready.version.to_string()),
            None => Update::None,
        };
    }

    fn install_update(&mut self, show: bool) {
        let Some(ready) = self.update.clone() else {
            return;
        };
        self.state.update = Update::Installing;
        // The installer asks this app to quit, so this thread has to stay responsive.
        let commands = self.commands.clone();
        std::thread::spawn(move || {
            if let Err(e) = ready.install(show) {
                let _ = commands.send(Command::UpdateFailed(text(e)));
            }
        });
    }

    // Sign-in

    fn update_login_state(&mut self) {
        self.state.login = if self.cloud.is_some() {
            Login::SignedIn
        } else if self.login.is_some() {
            Login::WaitingForBrowser
        } else if self.config.sonos.is_complete() {
            Login::SignedOut
        } else {
            Login::NotConfigured
        };
    }

    fn use_cloud(&mut self, tokens: Tokens) {
        self.cloud = Some(CloudBackend::new(
            self.config.sonos.clone(),
            tokens,
            secrets::store,
        ));
    }

    fn sign_in(&mut self) -> Result<(), String> {
        // Pick up credentials that were just added to the file.
        self.config.sonos = Config::load().map_err(text)?.sonos;
        self.update_login_state();
        let pending = PendingLogin::new(self.config.sonos.clone()).map_err(text)?;
        self.login = None;
        let commands = self.commands.clone();
        let listener = CallbackListener::start(move |address| {
            let _ = commands.send(Command::FinishSignIn(address));
        })
        .map_err(|e| format!("Could not wait for the browser: {e}"))?;
        self.state.open_url = Some(pending.authorize_url());
        self.login = Some((pending, listener));
        self.update_login_state();
        Ok(())
    }

    fn finish_sign_in(&mut self, address: &str) -> Result<(), String> {
        let Some((pending, _)) = &self.login else {
            return Ok(());
        };
        let tokens = match pending.finish(address) {
            Ok(tokens) => tokens,
            Err(Error::LoginRequired) => {
                return Err("Sonos rejected the sign-in. Check the developer credentials.".into());
            }
            Err(e) => return Err(text(e)),
        };
        secrets::store(&tokens);
        self.login = None;
        self.use_cloud(tokens);
        self.update_login_state();
        self.poll();
        Ok(())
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
