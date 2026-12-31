//! Linux capture. `pactl` and `parec` work the same on PulseAudio and on PipeWire's
//! PulseAudio server, and avoid linking against either.

use std::{
    io::Read,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, bail};
use crossbeam_channel::Sender;

use crate::{Capture, DriverInstall, Kind, Packet, RATE, Source, Support, device::kind_of};

const SINK: &str = "roomferry";
const MISSING: &str = "pactl not found; install pulseaudio-utils";

pub struct Guard(Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn pactl(args: &[&str]) -> anyhow::Result<String> {
    let output = Command::new("pactl")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .context(MISSING)?;
    if !output.status.success() {
        bail!(
            "pactl {}: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A null sink named "RoomFerry" that exists while the app runs.
pub struct VirtualDevice {
    module: Option<String>,
}

impl VirtualDevice {
    pub const SUPPORT: Support = Support::BuiltIn;

    pub fn create() -> anyhow::Result<Self> {
        let sink_name = format!("sink_name={SINK}");
        let rate = format!("rate={RATE}");
        let args = [
            "module-null-sink",
            &sink_name,
            "sink_properties=device.description=RoomFerry",
            &rate,
            "channels=2",
        ];
        if pactl(&["list", "short", "sinks"])?
            .lines()
            .any(|l| l.split('\t').nth(1) == Some(SINK))
        {
            // Adopt a sink that a killed run left behind, but not one the user set up.
            let module = pactl(&["list", "short", "modules"])?
                .lines()
                .filter_map(|l| l.split_once('\t'))
                .find(|(_, module)| module.split_whitespace().collect::<Vec<_>>() == args)
                .map(|(id, _)| id.to_owned());
            return Ok(Self { module });
        }
        let module = pactl(&[&["load-module"], &args[..]].concat())?;
        Ok(Self {
            module: Some(module.trim().to_owned()),
        })
    }
}

impl Drop for VirtualDevice {
    fn drop(&mut self) {
        if let Some(module) = &self.module {
            let _ = pactl(&["unload-module", module]);
        }
    }
}

/// Nothing to install; the sink is created on demand.
pub fn install_driver() -> anyhow::Result<DriverInstall> {
    Ok(DriverInstall::Ready)
}

/// Id of the output the system plays to.
pub fn default_output() -> Option<String> {
    Some(pactl(&["get-default-sink"]).ok()?.trim().to_owned())
}

pub fn sources() -> anyhow::Result<Vec<Source>> {
    let list = pactl(&["list", "sinks"])?;
    let mut sources = Vec::new();
    let mut id = None;
    for line in list.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix("Name: ") {
            id = Some(name.to_owned());
        } else if let Some(name) = line.strip_prefix("Description: ")
            && let Some(id) = id.take()
        {
            sources.push(Source {
                kind: if id == SINK {
                    Kind::Virtual
                } else {
                    kind_of(name)
                },
                id,
                name: name.to_owned(),
            });
        }
    }
    sources.sort_by_key(|s| (s.kind != Kind::Virtual, s.name.clone()));
    Ok(sources)
}

/// Make `source` the default output, so new sounds go to Sonos.
pub fn route_system_audio(source: &Source) -> anyhow::Result<()> {
    pactl(&["set-default-sink", &source.id]).map(drop)
}

pub(crate) fn capture(source: &Source, tx: Sender<Packet>) -> anyhow::Result<Capture> {
    let mut child = Command::new("parec")
        .args([
            "--format=s16le",
            "--channels=2",
            "--latency-msec=20",
            "--client-name=RoomFerry",
        ])
        .arg(format!("--rate={RATE}"))
        .arg(format!("--device={}.monitor", source.id))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("parec not found; install pulseaudio-utils")?;
    let mut out = child.stdout.take().context("no output from parec")?;
    let failed = Arc::new(AtomicBool::new(false));
    let ended = failed.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 1920]; // 10 ms
        while out.read_exact(&mut buf).is_ok() {
            let samples = buf
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                .collect::<Vec<f32>>();
            let packet = Packet {
                samples,
                rate: RATE,
                channels: 2,
            };
            if tx.send(packet).is_err() {
                break;
            }
        }
        ended.store(true, Ordering::Relaxed);
    });
    Ok(Capture {
        failed,
        _guard: Guard(child),
    })
}
