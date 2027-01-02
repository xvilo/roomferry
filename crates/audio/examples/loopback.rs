//! Plays a quiet tone into the virtual device and checks that it comes out of the
//! HTTP stream. Nothing is audible unless something else listens to that device.
//! Pass `--list` to only list devices, or `--system` to play the tone on the current output
//! and capture what the computer plays. On macOS, that output should then stay silent.

#[cfg(any(windows, target_os = "macos"))]
fn main() -> anyhow::Result<()> {
    use std::{
        io::{Read, Write},
        net::TcpStream,
        time::{Duration, Instant},
    };

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use roomferry_audio::{Kind, Server, Stream, prefer, sources};

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let all = sources()?;
    for s in &all {
        println!(
            "{} {}",
            if s.kind == Kind::Virtual {
                "[virtual]"
            } else {
                "         "
            },
            s.name
        );
    }
    if std::env::args().any(|a| a == "--list") {
        return Ok(());
    }
    let system = std::env::args().any(|a| a == "--system");
    let source = if system {
        all.iter().find(|s| s.kind == Kind::System)
    } else {
        prefer(&all, None)
    }
    .ok_or_else(|| anyhow::anyhow!("no such device"))?;
    let server = Server::start(Duration::ZERO)?;
    let stream = Stream::start(source, &server, system && cfg!(target_os = "macos"))?;

    let host = cpal::default_host();
    let device = if source.kind == Kind::System {
        host.default_output_device()
    } else {
        host.device_by_id(&source.id.parse()?)
    }
    .unwrap();
    let config: cpal::StreamConfig = device.default_output_config()?.into();
    let (rate, channels) = (config.sample_rate as f32, config.channels as usize);
    let mut n = 0f32;
    let tone = device.build_output_stream(
        config,
        move |out: &mut [f32], _: &_| {
            for frame in out.chunks_mut(channels) {
                let s = (n * 1000.0 * std::f32::consts::TAU / rate).sin() * 0.05;
                n = (n + 1.0) % rate;
                frame.fill(0.0);
                frame[..channels.min(2)].fill(s);
            }
        },
        |e| eprintln!("{e}"),
        None,
    )?;

    let url = server.url_for(None)?;
    let (_, path) = url
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let mut http = TcpStream::connect(("127.0.0.1", server.port()))?;
    write!(http, "GET /{path} HTTP/1.1\r\n\r\n")?;
    tone.play()?;
    let begin = Instant::now();
    let mut audio = vec![0; 4 * 48_000 * 3];
    http.read_exact(&mut audio)?;
    println!("3 s of audio took {:.2} s", begin.elapsed().as_secs_f32());

    // The response head is not a multiple of the frame size, so realign on "data".
    let start = audio.windows(4).position(|w| w == b"data").unwrap() + 8;
    let left: Vec<i16> = audio[start..]
        .chunks_exact(4)
        .map(|f| i16::from_le_bytes([f[0], f[1]]))
        .collect();
    let last = &left[left.len() - 48_000..];
    let peak = last.iter().map(|s| s.unsigned_abs()).max().unwrap();
    let hz = last.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    println!(
        "peak {peak} (expect ~1638), {hz} Hz (expect ~1000), meter {:.3}",
        stream.take_level()
    );
    Ok(())
}

#[cfg(target_os = "linux")]
fn main() {
    println!("{:#?}", roomferry_audio::sources());
}
