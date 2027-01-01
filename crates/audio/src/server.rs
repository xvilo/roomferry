use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};

use crate::{FRAME_BYTES, RATE};

const PREFERRED_PORT: u16 = 47_810;
/// Packets are about 10 ms, so a stalled player loses audio after roughly 2 s.
const QUEUE: usize = 200;
/// WAV sizes are 32-bit, so one connection lasts about six hours.
const DATA_BYTES: u32 = (u32::MAX - 44) / FRAME_BYTES as u32 * FRAME_BYTES as u32;

/// Serves the live stream to players over HTTP.
#[derive(Clone)]
pub struct Server {
    shared: Arc<Shared>,
    port: u16,
}

struct Shared {
    clients: Mutex<Vec<Sender<Arc<[u8]>>>>,
    connected: AtomicUsize,
    ran_out: AtomicBool,
    /// Unguessable, so other devices on the LAN can't listen in.
    path: String,
    preroll: Duration,
}

impl Server {
    /// `preroll` of silence is sent up front. More survives worse Wi-Fi but adds delay.
    pub fn start(preroll: Duration) -> anyhow::Result<Self> {
        // A stable port lets one firewall rule keep working.
        let listener = TcpListener::bind(("0.0.0.0", PREFERRED_PORT))
            .or_else(|_| TcpListener::bind(("0.0.0.0", 0)))?;
        let port = listener.local_addr()?.port();
        let mut token = [0u8; 16];
        getrandom::fill(&mut token).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
        let token: String = token.iter().map(|b| format!("{b:02x}")).collect();
        let shared = Arc::new(Shared {
            clients: Mutex::default(),
            connected: AtomicUsize::new(0),
            ran_out: AtomicBool::new(false),
            path: format!("/{token}/roomferry.wav"),
            preroll,
        });
        let accept = shared.clone();
        std::thread::Builder::new()
            .name("stream-server".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let shared = accept.clone();
                    std::thread::spawn(move || {
                        let peer = stream.peer_addr().ok();
                        if let Err(e) = shared.serve(stream) {
                            log::info!("stream client {peer:?} left: {e}");
                        }
                    });
                }
            })?;
        log::info!("stream server on port {port}");
        Ok(Self { shared, port })
    }

    /// Stream address as seen from `player`, choosing the interface that reaches it.
    pub fn url_for(&self, player: Option<IpAddr>) -> anyhow::Result<String> {
        // Connecting a UDP socket only consults the routing table; nothing is sent.
        let socket = UdpSocket::bind(("0.0.0.0", 0))?;
        socket.connect((player.unwrap_or(IpAddr::from([192, 0, 2, 1])), 1400))?;
        let ip = socket.local_addr()?.ip();
        Ok(format!("http://{ip}:{}{}", self.port, self.shared.path))
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Number of players receiving audio now.
    pub fn connected(&self) -> usize {
        self.shared.connected.load(Ordering::Relaxed)
    }

    /// True once after a connection reached the WAV size limit and needs a new `Play`.
    pub fn take_ran_out(&self) -> bool {
        self.shared.ran_out.swap(false, Ordering::Relaxed)
    }

    pub(crate) fn broadcast(&self, packet: Arc<[u8]>) {
        self.shared
            .clients
            .lock()
            .unwrap()
            .retain(|c| match c.try_send(packet.clone()) {
                Ok(()) | Err(TrySendError::Full(_)) => true,
                Err(TrySendError::Disconnected(_)) => false,
            });
    }

    /// End all current connections.
    pub(crate) fn disconnect(&self) {
        self.shared.clients.lock().unwrap().clear();
    }
}

impl Shared {
    fn serve(&self, stream: TcpStream) -> std::io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        stream.set_nodelay(true)?;
        let mut writer = stream.try_clone()?;
        let mut reader = BufReader::new(stream).take(16 * 1024);
        let mut request = String::new();
        reader.read_line(&mut request)?;
        let mut line = String::new();
        while line != "\r\n" && line != "\n" {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
        }
        let mut parts = request.split_whitespace();
        let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if path != self.path || !matches!(method, "GET" | "HEAD") {
            return writer.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
        log::info!("{method} from {:?}", writer.peer_addr());
        write!(
            writer,
            "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nAccept-Ranges: none\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            DATA_BYTES as u64 + 44
        )?;
        if method == "HEAD" {
            return Ok(());
        }
        // Register first so audio captured while the preroll is sent is queued, not lost.
        let (tx, rx) = bounded(QUEUE);
        self.clients.lock().unwrap().push(tx);
        writer.write_all(&wav_header())?;
        self.connected.fetch_add(1, Ordering::Relaxed);
        let result = self.pump(&mut writer, rx);
        self.connected.fetch_sub(1, Ordering::Relaxed);
        result
    }

    fn pump(&self, writer: &mut TcpStream, rx: Receiver<Arc<[u8]>>) -> std::io::Result<()> {
        let preroll = (self.preroll.as_millis() as usize * RATE as usize / 1000) * FRAME_BYTES;
        writer.write_all(&vec![0; preroll])?;
        let mut left = DATA_BYTES as usize - preroll;
        for packet in rx {
            let part = &packet[..packet.len().min(left)];
            writer.write_all(part)?;
            left -= part.len();
            if left == 0 {
                self.ran_out.store(true, Ordering::Relaxed);
                break;
            }
        }
        Ok(())
    }
}

fn wav_header() -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend(b"RIFF");
    h.extend((DATA_BYTES + 36).to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(1u16.to_le_bytes()); // PCM
    h.extend(2u16.to_le_bytes());
    h.extend(RATE.to_le_bytes());
    h.extend((RATE * FRAME_BYTES as u32).to_le_bytes());
    h.extend((FRAME_BYTES as u16).to_le_bytes());
    h.extend(16u16.to_le_bytes());
    h.extend(b"data");
    h.extend(DATA_BYTES.to_le_bytes());
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_describes_48_khz_16_bit_stereo() {
        let header = wav_header();
        let u16_at = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
        let u32_at = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
        assert_eq!(header.len(), 44);
        assert_eq!(
            (&header[..4], &header[8..16]),
            (&b"RIFF"[..], &b"WAVEfmt "[..])
        );
        assert_eq!((u16_at(20), u16_at(22), u16_at(34)), (1, 2, 16));
        assert_eq!((u32_at(24), u32_at(28), u16_at(32)), (48_000, 192_000, 4));
        assert_eq!(&header[36..40], b"data");
        assert_eq!(u32_at(4), u32_at(40) + 36);
    }
}
