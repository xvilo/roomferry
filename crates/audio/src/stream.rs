use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, RecvTimeoutError, unbounded};

use crate::{Capture, FRAME_BYTES, Packet, RATE, Server, Source, convert::Converter, platform};

/// A capture feeding a [`Server`]. Dropping it stops both ends.
pub struct Stream {
    server: Server,
    failed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    pump: Option<JoinHandle<()>>,
    capture: Option<Capture>,
}

impl Stream {
    pub fn start(source: &Source, server: &Server) -> anyhow::Result<Self> {
        let (tx, rx) = unbounded();
        let capture = platform::capture(source, tx)?;
        let format = (capture.rate, capture.channels);
        log::info!(
            "capturing {} at {} Hz, {} channels",
            source.name,
            format.0,
            format.1
        );
        Ok(Self::run(
            server,
            rx,
            format,
            capture.failed.clone(),
            Some(capture),
        ))
    }

    fn run(
        server: &Server,
        rx: Receiver<Packet>,
        (rate, channels): (u32, usize),
        failed: Arc<AtomicBool>,
        capture: Option<Capture>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let pump = {
            let (server, stop, level) = (server.clone(), stop.clone(), level.clone());
            let converter = Converter::new(rate, channels);
            std::thread::spawn(move || pump(&server, &rx, converter, &stop, &level))
        };
        Self {
            server: server.clone(),
            failed,
            stop,
            level,
            pump: Some(pump),
            capture,
        }
    }

    /// The device went away or the OS ended the capture.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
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

fn pump(
    server: &Server,
    rx: &Receiver<Packet>,
    mut converter: Converter,
    stop: &AtomicBool,
    level: &AtomicU32,
) {
    // Many devices deliver nothing at all while no app is playing. Players drop a
    // stream that dries up, so gaps are filled with silence up to the wall clock.
    let mut started = Instant::now();
    let mut sent = 0u64;
    let mut last_audio = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let samples = match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(packet) => {
                last_audio = Instant::now();
                converter.convert(&packet)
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
        let _stream = Stream::run(&server, rx, (RATE, 2), Default::default(), None);
        let mut client = get(&server.url_for(None).unwrap());
        // Nothing is captured, yet half a second of audio takes about half a second.
        let begin = Instant::now();
        let silence = body(&mut client, 44 + RATE as usize * FRAME_BYTES / 2);
        let took = begin.elapsed().as_secs_f32();
        assert!((0.3..0.9).contains(&took), "took {took}");
        assert_eq!(&silence[..4], b"RIFF");
        assert!(silence[44..].iter().all(|b| *b == 0));
        assert_eq!(server.connected(), 1);

        tx.send(vec![0.5; 960]).unwrap();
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
        let mut client = get(&format!("http://x:{}/guess/roomcast.wav", server.port()));
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 404"));
    }
}
