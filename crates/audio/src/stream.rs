use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::Context;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};

#[cfg(windows)]
use crate::mute::Mute;
use crate::{
    Capture, FRAME_BYTES, Kind, Packet, RATE, Server, Source, convert::Converter, platform,
};

/// A capture feeding a [`Server`]. Dropping it stops both ends.
pub struct Stream {
    server: Server,
    stop: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    pump: Option<JoinHandle<()>>,
    packets: Sender<Packet>,
    source: Source,
    /// Id of the device being captured and, for [`Kind::System`], followed.
    device: Option<String>,
    capture: Option<Capture>,
    mute_here: bool,
    #[cfg(windows)]
    mute: Option<Mute>,
    next_check: Instant,
}

impl Stream {
    /// `mute_here` silences this computer meanwhile, where [`crate::can_mute`].
    pub fn start(source: &Source, server: &Server, mute_here: bool) -> anyhow::Result<Self> {
        let (packets, rx) = unbounded();
        let mut stream = Self::run(server, source.clone(), packets, rx);
        stream.mute_here = mute_here;
        stream.attach()?;
        Ok(stream)
    }

    fn run(server: &Server, source: Source, packets: Sender<Packet>, rx: Receiver<Packet>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let pump = {
            let (server, stop, level) = (server.clone(), stop.clone(), level.clone());
            std::thread::spawn(move || pump(&server, &rx, &stop, &level))
        };
        Self {
            server: server.clone(),
            stop,
            level,
            pump: Some(pump),
            packets,
            source,
            device: None,
            capture: None,
            mute_here: false,
            #[cfg(windows)]
            mute: None,
            next_check: Instant::now(),
        }
    }

    /// Capture the device `source` stands for right now.
    fn attach(&mut self) -> anyhow::Result<()> {
        self.capture = None;
        let mut device = self.source.clone();
        if device.kind == Kind::System {
            device.id = platform::default_output().context("this computer has no audio output")?;
        }
        #[cfg(windows)]
        let changed = self.device.as_ref() != Some(&device.id);
        self.capture = Some(platform::capture(
            &device,
            self.mute_here,
            self.packets.clone(),
        )?);
        self.device = Some(device.id);
        #[cfg(windows)]
        if changed {
            self.apply_mute();
        }
        Ok(())
    }

    #[cfg(windows)]
    fn apply_mute(&mut self) {
        // Unmute the old device before looking at the new one.
        self.mute = None;
        if let Some(id) = &self.device
            && self.mute_here
            && self.source.kind != Kind::Virtual
        {
            self.mute = Mute::new(id)
                .inspect_err(|e| log::warn!("could not mute: {e}"))
                .ok();
        }
    }

    /// The capture itself mutes on macOS, so changing that takes a new one.
    #[cfg(target_os = "macos")]
    fn change_mute(&mut self) {
        if self.source.kind == Kind::System
            && let Err(e) = self.attach()
        {
            // `keep_alive` tries again.
            log::warn!("could not change the capture: {e:#}");
        }
    }

    #[cfg(windows)]
    fn change_mute(&mut self) {
        self.apply_mute();
    }

    #[cfg(target_os = "linux")]
    fn change_mute(&mut self) {}

    pub fn set_mute_here(&mut self, mute: bool) {
        if self.mute_here != mute {
            self.mute_here = mute;
            self.change_mute();
        }
    }

    /// Call regularly. Follows the system when it switches outputs; players hear
    /// silence for a moment. Returns `false` once the capture is lost for good.
    pub fn keep_alive(&mut self) -> bool {
        let failed = self
            .capture
            .as_ref()
            .is_none_or(|c| c.failed.load(Ordering::Relaxed));
        if self.source.kind != Kind::System {
            return !failed;
        }
        if Instant::now() >= self.next_check {
            self.next_check = Instant::now() + Duration::from_secs(1);
            let current = platform::default_output();
            if (failed || current != self.device)
                && current.is_some()
                && let Err(e) = self.attach()
            {
                log::warn!("could not switch output: {e:#}");
            }
        }
        true
    }

    /// Loudest sample since the last call, 0 to 1.
    pub fn take_level(&self) -> f32 {
        self.level.swap(0, Ordering::Relaxed) as f32 / 32768.0
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.capture = None;
        if let Some(pump) = self.pump.take() {
            let _ = pump.join();
        }
        self.server.disconnect();
    }
}

fn pump(server: &Server, rx: &Receiver<Packet>, stop: &AtomicBool, level: &AtomicU32) {
    let mut converter = Converter::new(RATE, 2);
    let mut format = (RATE, 2);
    // Many devices deliver nothing at all while no app is playing. Players drop a
    // stream that dries up, so gaps are filled with silence up to the wall clock.
    let mut started = Instant::now();
    let mut sent = 0u64;
    let mut last_audio = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let samples = match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(packet) => {
                last_audio = Instant::now();
                // Another output may use another format.
                if format != (packet.rate, packet.channels) {
                    format = (packet.rate, packet.channels);
                    converter = Converter::new(packet.rate, packet.channels);
                }
                converter.convert(&packet.samples)
            }
            Err(RecvTimeoutError::Timeout) => {
                if last_audio.elapsed() < Duration::from_millis(60) {
                    continue;
                }
                let due = (started.elapsed().as_secs_f64() * RATE as f64) as u64;
                let mut missing = due.saturating_sub(sent);
                if missing > RATE as u64 / 2 {
                    // The computer slept; don't replay the whole gap.
                    started = Instant::now();
                    sent = 0;
                    missing = RATE as u64 / 50;
                }
                vec![0; missing as usize * 2]
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if samples.is_empty() {
            continue;
        }
        sent += samples.len() as u64 / 2;
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        level.fetch_max(peak as u32, Ordering::Relaxed);
        let mut bytes = Vec::with_capacity(samples.len() / 2 * FRAME_BYTES);
        samples
            .iter()
            .for_each(|s| bytes.extend_from_slice(&s.to_le_bytes()));
        server.broadcast(bytes.into());
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpStream,
    };

    use super::*;

    fn get(url: &str) -> TcpStream {
        let (host, path) = url
            .strip_prefix("http://")
            .unwrap()
            .split_once('/')
            .unwrap();
        let port = host.split(':').nth(1).unwrap();
        let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        write!(stream, "GET /{path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        stream
    }

    fn body(stream: &mut TcpStream, bytes: usize) -> Vec<u8> {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut b = [0];
            stream.read_exact(&mut b).unwrap();
            head.push(b[0]);
        }
        assert!(head.starts_with(b"HTTP/1.1 200"));
        let mut body = vec![0; bytes];
        stream.read_exact(&mut body).unwrap();
        body
    }

    #[test]
    fn streams_audio_and_fills_gaps_with_silence_in_real_time() {
        let server = Server::start(Duration::ZERO).unwrap();
        let (tx, rx) = unbounded();
        let source = Source {
            id: "test".into(),
            name: "Test".into(),
            kind: Kind::Virtual,
        };
        let _stream = Stream::run(&server, source, tx.clone(), rx);
        let mut client = get(&server.url_for(None).unwrap());
        // Nothing is captured, yet half a second of audio takes about half a second.
        let begin = Instant::now();
        let silence = body(&mut client, 44 + RATE as usize * FRAME_BYTES / 2);
        let took = begin.elapsed().as_secs_f32();
        assert!((0.3..0.9).contains(&took), "took {took}");
        assert_eq!(&silence[..4], b"RIFF");
        assert!(silence[44..].iter().all(|b| *b == 0));
        assert_eq!(server.connected(), 1);

        let samples = vec![0.5; 960];
        tx.send(Packet {
            samples,
            rate: RATE,
            channels: 2,
        })
        .unwrap();
        let mut rest = vec![0; 40_000];
        client.read_exact(&mut rest).unwrap();
        assert!(
            rest.chunks_exact(2)
                .any(|b| i16::from_le_bytes([b[0], b[1]]) == 16384)
        );
    }

    #[test]
    fn wrong_path_is_refused() {
        let server = Server::start(Duration::ZERO).unwrap();
        let mut client = get(&format!("http://x:{}/guess/roomferry.wav", server.port()));
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 404"));
    }
}

#[cfg(all(test, windows))]
mod mute_tests {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    use super::*;
    use crate::mute::is_muted;

    /// Uses a device other than the default one, muted, so nothing is heard.
    #[test]
    #[ignore = "needs a second audio output"]
    fn captures_a_muted_output_and_unmutes_it() {
        let default = platform::default_output();
        let sources = platform::sources().unwrap();
        // Playing first keeps this honest: the device must be usable at all.
        let (source, device) = sources
            .iter()
            .filter(|s| s.kind == Kind::Output && Some(&s.id) != default.as_ref())
            .find_map(|s| {
                let device = cpal::default_host().device_by_id(&s.id.parse().ok()?)?;
                (!is_muted(&s.id).ok()?).then_some((s, device))
            })
            .expect("no spare output");
        let server = Server::start(Duration::ZERO).unwrap();
        let stream = Stream::start(source, &server, true).unwrap();
        assert!(is_muted(&source.id).unwrap());
        let config = device.default_output_config().unwrap().into();
        let tone = device
            .build_output_stream(
                config,
                |out: &mut [f32], _: &_| out.fill(0.02),
                |_| {},
                None,
            )
            .unwrap();
        tone.play().unwrap();
        std::thread::sleep(Duration::from_millis(700));
        assert!((stream.take_level() - 0.02).abs() < 0.002);
        drop(tone);
        drop(stream);
        assert!(!is_muted(&source.id).unwrap());

        // Killed while muted: the next start puts the sound back.
        std::mem::forget(Mute::new(&source.id).unwrap());
        assert!(is_muted(&source.id).unwrap());
        crate::recover_mute();
        assert!(!is_muted(&source.id).unwrap());
    }
}
