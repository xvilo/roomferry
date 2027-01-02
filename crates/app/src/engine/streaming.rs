//! Captures this computer's sound and keeps Sonos playing it.

use std::time::{Duration, Instant};

use roomferry_audio::{DriverInstall, Kind, Server, Stream, prefer};
use roomferry_sonos::PlayState;

use super::{Command, Handled, Streaming, Worker, text};

const TITLE: &str = "RoomFerry";
/// How long players get to open the stream before we call it a problem.
const GRACE: Duration = Duration::from_secs(8);
/// How long the sound may be missing from the start before we explain what could block it.
const SILENT: Duration = Duration::from_secs(10);

const NO_SOUND: &str = "No sound from this Mac yet. If something is playing, allow RoomFerry under System Settings > Privacy & Security > Screen & System Audio Recording, then start again.";

pub(super) struct Live {
    pub(super) stream: Stream,
    /// Coordinator of the group we play on.
    pub(super) room: String,
    pub(super) url: String,
    pub(super) since: Instant,
    /// Consecutive polls in which the group had another source loaded.
    pub(super) replaced: u8,
    /// Whether to look out for a capture that never delivers any sound.
    expect_sound: bool,
    listeners: Listeners,
}

/// Why no player is fetching the audio.
#[derive(Debug, PartialEq, Eq)]
enum Problem {
    /// No player has fetched audio for a while, which a firewall on this computer
    /// usually causes.
    Unreachable,
    /// Someone stopped playback on Sonos.
    Stopped,
}

/// Keeps track of whether players fetch the audio.
struct Listeners {
    /// When a player last fetched audio, or when the stream started.
    heard: Instant,
    reported: bool,
}

impl Listeners {
    fn new(now: Instant) -> Self {
        Self {
            heard: now,
            reported: false,
        }
    }

    /// `connected` is the number of players fetching audio at `now`; `idle_on_sonos`
    /// is whether Sonos says the group isn't playing. Being unreachable is reported
    /// once per silence, so the notice stays away after the user dismissed it.
    fn check(&mut self, connected: usize, idle_on_sonos: bool, now: Instant) -> Option<Problem> {
        if connected > 0 {
            self.heard = now;
            self.reported = false;
            return None;
        }
        let quiet = now.duration_since(self.heard);
        if quiet <= GRACE {
            None
        } else if idle_on_sonos && quiet > GRACE * 4 {
            Some(Problem::Stopped)
        } else if self.reported {
            None
        } else {
            self.reported = true;
            Some(Problem::Unreachable)
        }
    }
}

impl Worker {
    pub(super) fn refresh_sources(&mut self) {
        match roomferry_audio::sources() {
            Ok(sources) => {
                self.state.source = prefer(&sources, self.config.source.as_deref()).cloned();
                self.state.sources = sources;
            }
            Err(e) => self.state.notice = Some(format!("Could not list audio devices: {e}")),
        }
    }

    pub(super) fn set_source(&mut self, id: String) -> Result<(), String> {
        self.remember(|c| c.source = Some(id.clone()));
        self.refresh_sources();
        if self.live.is_some() {
            self.stop();
            self.start_stream()?;
        }
        Ok(())
    }

    pub(super) fn start_stream(&mut self) -> Result<(), String> {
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
            // macOS gives silence, not an error, to an app that may not record sound.
            expect_sound: cfg!(target_os = "macos") && source.kind == Kind::System,
            listeners: Listeners::new(Instant::now()),
        });
        self.next_poll = Instant::now() + Duration::from_secs(1);
        Ok(())
    }

    pub(super) fn stop(&mut self) {
        let Some(live) = self.live.take() else { return };
        if let Some(group) = self.group_with(&live.room)
            && let Err(e) = self.backend().stop_stream(&group, &live.url)
        {
            log::warn!("stop: {e}");
        }
        self.end_stream();
    }

    pub(super) fn end_stream(&mut self) {
        self.live = None;
        self.state.streaming = Streaming::Off;
        self.state.level = 0.0;
    }

    /// Someone may pick other music in the Sonos app; let go when that happens.
    pub(super) fn check_still_ours(&mut self) {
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

    pub(super) fn watch_stream(&mut self) {
        let capturing = self.live.as_mut().is_some_and(|l| l.stream.keep_alive());
        let idle_on_sonos = self
            .live
            .as_ref()
            .and_then(|live| self.group_with(&live.room))
            .is_some_and(|group| group.state == PlayState::Idle);
        let (Some(live), Some(server)) = (&mut self.live, &self.server) else {
            return;
        };
        let level = live.stream.take_level();
        if level > 0.0 {
            live.expect_sound = false;
        } else if live.expect_sound && live.since.elapsed() > SILENT {
            live.expect_sound = false;
            self.state.notice = Some(NO_SOUND.into());
        }
        // Quantised so that tiny changes don't redraw the window.
        self.state.level = (level.sqrt() * 50.0).round() / 50.0;
        if !capturing {
            self.stop();
            self.refresh_sources();
            self.state.notice = Some("The audio device stopped working. Start again.".into());
            return;
        }
        let connected = server.connected();
        self.state.streaming = if connected > 0 {
            Streaming::Live
        } else {
            Streaming::Connecting
        };
        match live
            .listeners
            .check(connected, idle_on_sonos, Instant::now())
        {
            Some(Problem::Stopped) => {
                self.state.notice = Some("Playback was stopped on Sonos.".into());
                self.stop();
                return;
            }
            Some(Problem::Unreachable) => {
                let port = server.port();
                self.state.notice = Some(format!(
                    "Sonos can't reach this computer. Allow RoomFerry in your firewall (TCP port {port})."
                ));
                return;
            }
            None => {}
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

    pub(super) fn stop_and_poll(&mut self) -> Handled {
        self.stop();
        self.poll();
        Ok(())
    }

    pub(super) fn route_system_audio(&mut self) -> Handled {
        match &self.state.source {
            Some(source) => roomferry_audio::route_system_audio(source).map_err(text),
            None => Ok(()),
        }
    }

    pub(super) fn install_driver(&mut self) -> Handled {
        // Waits for a password prompt, so keep it off this thread.
        let commands = self.commands.clone();
        std::thread::spawn(move || {
            let result = roomferry_audio::install_driver().map_err(text);
            let _ = commands.send(Command::DriverInstalled(result));
        });
        Ok(())
    }

    pub(super) fn driver_installed(&mut self, result: Result<DriverInstall, String>) -> Handled {
        match result.map_err(|e| format!("Driver not installed: {e}"))? {
            DriverInstall::Ready => {
                // coreaudiod restarts to load the driver.
                std::thread::sleep(Duration::from_secs(2));
                self.refresh_sources();
            }
            DriverInstall::NeedsRestart => {
                self.refresh_sources();
                self.state.notice = Some("Restart Windows to finish installing VB-Cable.".into());
            }
            DriverInstall::NotAvailable => {
                self.state.open_url = Some(roomferry_audio::setup_url().into());
            }
        }
        Ok(())
    }

    pub(super) fn set_mute_here(&mut self, mute: bool) -> Handled {
        self.remember(|c| c.mute_here = mute);
        self.state.mute_here = mute;
        if let Some(live) = &mut self.live {
            live.stream.set_mute_here(mute);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn players_get_time_to_connect() {
        let start = Instant::now();
        let mut listeners = Listeners::new(start);
        assert_eq!(listeners.check(0, false, start + GRACE), None);
        assert_eq!(
            listeners.check(0, false, start + GRACE + SECOND),
            Some(Problem::Unreachable)
        );
    }

    #[test]
    fn a_stream_that_sonos_stopped_ends() {
        let start = Instant::now();
        let mut listeners = Listeners::new(start);
        let late = start + GRACE * 4 + SECOND;
        assert_eq!(listeners.check(0, true, late), Some(Problem::Stopped));
        assert_eq!(listeners.check(0, false, late), Some(Problem::Unreachable));
    }

    #[test]
    fn the_firewall_notice_comes_once_so_it_can_be_dismissed() {
        let start = Instant::now();
        let mut listeners = Listeners::new(start);
        let late = start + GRACE + SECOND;
        assert_eq!(listeners.check(0, false, late), Some(Problem::Unreachable));
        assert_eq!(listeners.check(0, false, late + SECOND), None);
    }

    #[test]
    fn a_short_gap_in_a_running_stream_is_not_a_firewall_problem() {
        let start = Instant::now();
        let mut listeners = Listeners::new(start);
        let later = start + GRACE * 5;
        assert_eq!(listeners.check(1, false, later), None);
        assert_eq!(listeners.check(0, false, later + SECOND), None);
        assert_eq!(listeners.check(0, false, later + SECOND * 2), None);
        assert_eq!(
            listeners.check(0, false, later + GRACE + SECOND),
            Some(Problem::Unreachable)
        );
    }

    #[test]
    fn a_stream_with_listeners_is_fine() {
        let start = Instant::now();
        let mut listeners = Listeners::new(start);
        assert_eq!(listeners.check(1, true, start + GRACE * 10), None);
    }
}
