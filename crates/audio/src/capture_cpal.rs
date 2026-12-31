//! Windows (WASAPI loopback) and macOS (Core Audio) capture.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::Context;
use cpal::{
    ErrorKind, SampleFormat, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use crossbeam_channel::Sender;

use crate::{Capture, Packet, Source, Support, device::virtual_rank};

pub type Guard = cpal::Stream;

/// On these systems a virtual device is a driver, so there is nothing to create here.
pub struct VirtualDevice;

impl VirtualDevice {
    pub const SUPPORT: Support = Support::NeedsDriver;

    pub fn create() -> anyhow::Result<Self> {
        Ok(Self)
    }
}

/// Install the driver shipped inside the app bundle, if there is one. macOS asks the
/// user for an administrator password. Returns `false` when nothing is bundled.
#[cfg(target_os = "macos")]
pub fn install_driver() -> anyhow::Result<bool> {
    let executable = std::env::current_exe()?;
    let driver = executable
        .parent()
        .context("no parent folder")?
        .join("../Resources/Roomcast.driver");
    if !driver.exists() {
        return Ok(false);
    }
    // The path is passed as an argument and quoted by AppleScript, never spliced in.
    const SCRIPT: &str = r#"on run argv
        set target to "/Library/Audio/Plug-Ins/HAL/Roomcast.driver"
        do shell script "rm -rf " & quoted form of target & " && cp -R " & quoted form of (item 1 of argv) & " " & quoted form of target & " && chown -R root:wheel " & quoted form of target & " && killall coreaudiod" with administrator privileges
    end run"#;
    let output = std::process::Command::new("osascript")
        .args(["-e", SCRIPT])
        .arg(driver.canonicalize()?)
        .output()?;
    if !output.status.success() {
        anyhow::bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(true)
}

/// Windows drivers must be signed by Microsoft, so none is bundled.
#[cfg(windows)]
pub fn install_driver() -> anyhow::Result<bool> {
    Ok(false)
}

/// Playback devices whose output can be captured, virtual ones first.
pub fn sources() -> anyhow::Result<Vec<Source>> {
    let mut sources: Vec<Source> = cpal::default_host()
        .output_devices()?
        .filter_map(|device| {
            let name = device.description().ok()?.name().to_owned();
            Some(Source {
                id: device.id().ok()?.to_string(),
                is_virtual: virtual_rank(&name).is_some(),
                name,
            })
        })
        .collect();
    sources.sort_by_key(|s| (virtual_rank(&s.name).unwrap_or(usize::MAX), s.name.clone()));
    Ok(sources)
}

/// Let the user pick the virtual device as the system output. Neither OS has a
/// supported API to change the default for them.
pub fn route_system_audio(_source: &Source) -> anyhow::Result<()> {
    #[cfg(windows)]
    std::process::Command::new("explorer.exe")
        .arg("ms-settings:sound")
        .spawn()?;
    #[cfg(target_os = "macos")]
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.Sound-Settings.extension")
        .spawn()?;
    Ok(())
}

pub(crate) fn capture(source: &Source, tx: Sender<Packet>) -> anyhow::Result<Capture> {
    let device = cpal::default_host()
        .device_by_id(&source.id.parse().context("bad device id")?)
        .with_context(|| format!("{} is not available", source.name))?;
    // A playback-only device is captured in loopback mode.
    let config = if device.supports_input() {
        device.default_input_config()
    } else {
        device.default_output_config()
    }?;
    let format = config.sample_format();
    let config: StreamConfig = config.into();
    let failed = Arc::new(AtomicBool::new(false));
    let on_error = {
        let failed = failed.clone();
        move |e: cpal::Error| {
            log::warn!("capture: {e}");
            if !matches!(e.kind(), ErrorKind::Xrun | ErrorKind::RealtimeDenied) {
                failed.store(true, Ordering::Relaxed);
            }
        }
    };
    macro_rules! build {
        ($t:ty, $to_f32:expr) => {
            device.build_input_stream(
                config,
                move |data: &[$t], _: &_| {
                    let _ = tx.send(data.iter().map($to_f32).collect());
                },
                on_error,
                None,
            )
        };
    }
    let stream = match format {
        SampleFormat::F32 => build!(f32, |s| *s),
        SampleFormat::I16 => build!(i16, |s| *s as f32 / 32768.0),
        SampleFormat::I32 => build!(i32, |s| *s as f32 / 2_147_483_648.0),
        other => anyhow::bail!("{} uses an unsupported format ({other})", source.name),
    }
    .with_context(|| format!("could not capture {}", source.name))?;
    stream.play()?;
    Ok(Capture {
        rate: config.sample_rate,
        channels: config.channels as usize,
        failed,
        _guard: stream,
    })
}
