//! A fake Sonos household on loopback, for tests and for working on the UI
//! without disturbing real speakers.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use crate::soap::escape;

#[derive(Clone)]
struct Speaker {
    id: String,
    name: String,
    host: String,
    coordinator: String,
    uri: String,
    playing: bool,
    volume: u8,
    muted: bool,
}

/// Sonos reports the average of the rooms as the volume of their group.
fn group_volume(speakers: &[Speaker], coordinator: &str) -> i32 {
    let members = speakers.iter().filter(|s| s.coordinator == coordinator);
    let (sum, count) = members.fold((0, 0), |(sum, count), s| {
        (sum + i32::from(s.volume), count + 1)
    });
    sum / count.max(1)
}

#[derive(Clone)]
pub struct MockHousehold {
    speakers: Arc<Mutex<Vec<Speaker>>>,
    /// Bytes of audio fetched by all players.
    pub received: Arc<AtomicU64>,
    /// Loudest 16-bit sample fetched.
    pub peak: Arc<AtomicU64>,
    /// Refuse local control, like a system that requires sign-in.
    pub locked: Arc<AtomicBool>,
}

impl MockHousehold {
    pub fn start(names: &[&str]) -> std::io::Result<Self> {
        let household = Self {
            speakers: Default::default(),
            received: Default::default(),
            peak: Default::default(),
            locked: Default::default(),
        };
        for (i, name) in names.iter().enumerate() {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let id = format!("RINCON_MOCK{i}");
            household.speakers.lock().unwrap().push(Speaker {
                id: id.clone(),
                name: (*name).into(),
                host: listener.local_addr()?.to_string(),
                coordinator: id.clone(),
                uri: format!("x-rincon-queue:{id}#0"),
                playing: false,
                volume: 20 + 5 * i as u8,
                muted: false,
            });
            let me = household.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let (me, id) = (me.clone(), id.clone());
                    std::thread::spawn(move || me.serve(stream, &id));
                }
            });
        }
        Ok(household)
    }

    pub fn hosts(&self) -> Vec<String> {
        self.speakers
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.host.clone())
            .collect()
    }

    /// The source loaded on the named room.
    pub fn uri(&self, name: &str) -> String {
        let speakers = self.speakers.lock().unwrap();
        speakers
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.uri.clone())
            .unwrap_or_default()
    }

    fn serve(&self, stream: TcpStream, id: &str) -> Option<()> {
        let mut reader = BufReader::new(stream);
        loop {
            let mut line = String::new();
            let (mut action, mut length) = (String::new(), 0);
            loop {
                line.clear();
                if reader.read_line(&mut line).ok()? == 0 {
                    return None;
                }
                let lower = line.to_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    length = v.trim().parse().ok()?;
                } else if lower.starts_with("soapaction:") {
                    action = line.split('#').nth(1)?.trim().trim_matches('"').into();
                } else if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).ok()?;
            if self.locked.load(Ordering::Relaxed) {
                let refusal = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n";
                reader.get_mut().write_all(refusal).ok()?;
                continue;
            }
            let body = String::from_utf8(body).ok()?;
            let doc = roxmltree::Document::parse(&body).ok()?;
            let arg = |name: &str| {
                doc.descendants()
                    .find(|n| n.tag_name().name() == name)
                    .and_then(|n| n.text())
                    .unwrap_or("")
                    .to_owned()
            };
            log::info!("mock {id}: {action} {}", arg("CurrentURI"));
            let (status, reply) = match self.act(id, &action, arg) {
                Some(out) => (
                    "200 OK",
                    format!("<u:{action}Response xmlns:u=\"mock\">{out}</u:{action}Response>"),
                ),
                None => (
                    "500 Internal Server Error",
                    "<errorCode>701</errorCode>".into(),
                ),
            };
            let xml = format!("<s:Envelope xmlns:s=\"soap\"><s:Body>{reply}</s:Body></s:Envelope>");
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n", xml.len());
            reader.get_mut().write_all((head + &xml).as_bytes()).ok()?;
        }
    }

    fn act(&self, id: &str, action: &str, arg: impl Fn(&str) -> String) -> Option<String> {
        let mut speakers = self.speakers.lock().unwrap();
        let me = speakers.iter().position(|s| s.id == id)?;
        Some(match action {
            "GetZoneGroupState" => {
                let mut xml = String::from("<ZoneGroupState><ZoneGroups>");
                for lead in speakers.iter().filter(|s| s.coordinator == s.id) {
                    xml += &format!("<ZoneGroup Coordinator=\"{0}\" ID=\"{0}:1\">", lead.id);
                    for s in speakers.iter().filter(|s| s.coordinator == lead.id) {
                        xml += &format!(
                            "<ZoneGroupMember UUID=\"{}\" Location=\"http://{}/x.xml\" ZoneName=\"{}\"/>",
                            s.id,
                            s.host,
                            escape(&s.name)
                        );
                    }
                    xml += "</ZoneGroup>";
                }
                xml += "</ZoneGroups></ZoneGroupState>";
                format!("<ZoneGroupState>{}</ZoneGroupState>", escape(&xml))
            }
            "SetAVTransportURI" => {
                let uri = arg("CurrentURI");
                let coordinator = uri.strip_prefix("x-rincon:").unwrap_or(id).to_owned();
                if !speakers.iter().any(|s| s.id == coordinator) {
                    return None;
                }
                speakers[me].coordinator = coordinator;
                speakers[me].uri = uri;
                speakers[me].playing = false;
                String::new()
            }
            "BecomeCoordinatorOfStandaloneGroup" => {
                speakers[me].coordinator = id.into();
                speakers[me].uri = String::new();
                speakers[me].playing = false;
                String::new()
            }
            "DelegateGroupCoordinationTo" => {
                let heir = arg("NewCoordinator");
                let (uri, playing) = (speakers[me].uri.clone(), speakers[me].playing);
                for s in speakers
                    .iter_mut()
                    .filter(|s| s.coordinator == id && s.id != id)
                {
                    s.coordinator = heir.clone();
                    if s.id == heir {
                        (s.uri, s.playing) = (uri.clone(), playing);
                    }
                }
                speakers[me].uri = String::new();
                speakers[me].playing = false;
                String::new()
            }
            "Play" => {
                if speakers[me].coordinator != id {
                    return None;
                }
                speakers[me].playing = true;
                let uri = speakers[me].uri.clone();
                if uri.starts_with("http://") {
                    let household = self.clone();
                    std::thread::spawn(move || household.listen(&uri));
                }
                String::new()
            }
            "Stop" => {
                speakers[me].playing = false;
                String::new()
            }
            "GetMediaInfo" => format!(
                "<CurrentURI>{}</CurrentURI><CurrentURIMetaData></CurrentURIMetaData>",
                escape(&speakers[me].uri)
            ),
            "GetTransportInfo" => format!(
                "<CurrentTransportState>{}</CurrentTransportState>",
                if speakers[me].playing {
                    "PLAYING"
                } else {
                    "STOPPED"
                }
            ),
            "GetGroupVolume" => {
                format!(
                    "<CurrentVolume>{}</CurrentVolume>",
                    group_volume(&speakers, id)
                )
            }
            "GetGroupMute" => format!("<CurrentMute>{}</CurrentMute>", speakers[me].muted as u8),
            "SetGroupVolume" => {
                let wanted: i32 = arg("DesiredVolume").parse().ok()?;
                let change = wanted - group_volume(&speakers, id);
                for s in speakers.iter_mut().filter(|s| s.coordinator == id) {
                    s.volume = (i32::from(s.volume) + change).clamp(0, 100) as u8;
                }
                String::new()
            }
            "SetGroupMute" => {
                speakers[me].muted = arg("DesiredMute") == "1";
                String::new()
            }
            "SnapshotGroupVolume" => String::new(),
            "GetVolume" => format!("<CurrentVolume>{}</CurrentVolume>", speakers[me].volume),
            "SetVolume" => {
                speakers[me].volume = arg("DesiredVolume").parse().ok()?;
                String::new()
            }
            _ => return None,
        })
    }

    /// Fetch a stream like a player would, until every room stops using it.
    fn listen(&self, uri: &str) -> Option<()> {
        let rest = uri.strip_prefix("http://")?;
        let (host, path) = rest.split_once('/')?;
        let mut stream = TcpStream::connect(host).ok()?;
        write!(
            stream,
            "GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        )
        .ok()?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        while line != "\r\n" {
            line.clear();
            if reader.read_line(&mut line).ok()? == 0 {
                return None;
            }
        }
        let mut header = [0; 44];
        reader.read_exact(&mut header).ok()?;
        let mut buf = [0; 3840];
        while self
            .speakers
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.playing && s.uri == uri)
        {
            reader.read_exact(&mut buf).ok()?;
            self.received.fetch_add(buf.len() as u64, Ordering::Relaxed);
            let peak = buf
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs() as u64)
                .max();
            self.peak.fetch_max(peak.unwrap_or(0), Ordering::Relaxed);
        }
        Some(())
    }
}
