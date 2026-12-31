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

use crate::{
    Capture, DriverInstall, Kind, Packet, Source, Support,
    device::{kind_of, order},
};

pub type Guard = cpal::Stream;

/// On these systems a virtual device is a driver, so there is nothing to create here.
pub struct VirtualDevice;

impl VirtualDevice {
    pub const SUPPORT: Support = if cfg!(windows) {
        Support::Optional
    } else {
        Support::NeedsDriver
    };

    pub fn create() -> anyhow::Result<Self> {
        Ok(Self)
    }
}

/// Install the driver shipped inside the app bundle, if there is one. macOS asks the
/// user for an administrator password.
#[cfg(target_os = "macos")]
pub fn install_driver() -> anyhow::Result<DriverInstall> {
    let executable = std::env::current_exe()?;
    let driver = executable
        .parent()
        .context("no parent folder")?
        .join("../Resources/RoomFerry.driver");
    if !driver.exists() {
        return Ok(DriverInstall::NotAvailable);
    }
    // The path is passed as an argument and quoted by AppleScript, never spliced in.
    // -X leaves the download mark behind, which could stop macOS from loading the driver.
    const SCRIPT: &str = r#"on run argv
        set target to "/Library/Audio/Plug-Ins/HAL/RoomFerry.driver"
        do shell script "rm -rf " & quoted form of target & " && cp -RX " & quoted form of (item 1 of argv) & " " & quoted form of target & " && chown -R root:wheel " & quoted form of target & " && killall coreaudiod" with administrator privileges
    end run"#;
    let output = std::process::Command::new("osascript")
        .args(["-e", SCRIPT])
        .arg(driver.canonicalize()?)
        .output()?;
    if !output.status.success() {
        anyhow::bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(DriverInstall::Ready)
}

/// Download VB-CABLE from its maker and run its installer, which shows the licence.
/// Windows asks for administrator rights.
#[cfg(windows)]
pub fn install_driver() -> anyhow::Result<DriverInstall> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Exit codes: 2 download failed, 3 not signed by the maker, 4 declined.
    const SCRIPT: &str = r#"
        $ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'
        $dir = Join-Path $env:TEMP ('roomferry-' + [guid]::NewGuid())
        try {
            New-Item -ItemType Directory $dir | Out-Null
            [Net.ServicePointManager]::SecurityProtocol = 'Tls12'
            Invoke-WebRequest -UseBasicParsing -OutFile "$dir\cable.zip" 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip'
            Expand-Archive "$dir\cable.zip" "$dir\cable"
            $setup = "$dir\cable\VBCABLE_Setup_x64.exe"
            $signature = Get-AuthenticodeSignature $setup
        } catch { exit 2 }
        if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '^CN=BUREL VINCENT Entrepreneur individuel,') { exit 3 }
        if ($env:ROOMFERRY_CHECK_ONLY) { Remove-Item -Recurse $dir; exit 0 }
        try { Start-Process $setup -Verb RunAs -Wait -WorkingDirectory "$dir\cable" } catch { exit 4 }
        Remove-Item -Recurse $dir -ErrorAction SilentlyContinue
        exit 0
    "#;
    let status = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .creation_flags(CREATE_NO_WINDOW)
        .status()?;
    match status.code() {
        Some(0) => Ok(DriverInstall::NeedsRestart),
        Some(2) => Ok(DriverInstall::NotAvailable),
        Some(3) => anyhow::bail!("the download is not signed by VB-Audio"),
        Some(4) => anyhow::bail!("the installer was not allowed to run"),
        code => anyhow::bail!("the installer failed ({code:?})"),
    }
}

/// Id of the output the system plays to.
pub fn default_output() -> Option<String> {
    let device = cpal::default_host().default_output_device()?;
    Some(device.id().ok()?.to_string())
}

/// Playback devices whose output can be captured, most useful first.
pub fn sources() -> anyhow::Result<Vec<Source>> {
    let mut sources: Vec<Source> = cpal::default_host()
        .output_devices()?
        .filter_map(|device| {
            let name = device.description().ok()?.name().to_owned();
            Some(Source {
                id: device.id().ok()?.to_string(),
                kind: kind_of(&name),
                name,
            })
        })
        .collect();
    if cfg!(windows) {
        sources.push(Source {
            id: "system".into(),
            name: "This computer's sound".into(),
            kind: Kind::System,
        });
    }
    sources.sort_by_key(order);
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

/// `source` is a concrete device; [`crate::Stream`] resolves [`Kind::System`].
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
    let (rate, channels) = (config.sample_rate, config.channels as usize);
    log::info!(
        "capturing {} at {rate} Hz, {channels} channels",
        source.name
    );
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
                    let _ = tx.send(Packet {
                        samples: data.iter().map($to_f32).collect(),
                        rate,
                        channels,
                    });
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
        failed,
        _guard: stream,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "downloads VB-CABLE"]
    fn cable_download_is_signed_by_its_maker() {
        // SAFETY: nothing else in this test binary reads this variable.
        unsafe { std::env::set_var("ROOMFERRY_CHECK_ONLY", "1") };
        assert_eq!(install_driver().unwrap(), DriverInstall::NeedsRestart);
    }
}
