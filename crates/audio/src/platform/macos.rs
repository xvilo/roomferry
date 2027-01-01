//! macOS: Core Audio capture, with RoomFerry's own driver as the virtual device.

use anyhow::Context;

pub(crate) use crate::capture_cpal::capture;
pub use crate::capture_cpal::{Guard, default_output};
use crate::{DriverInstall, Source, Support, capture_cpal, device::order};

/// The virtual device is a driver, so there is nothing to create here.
pub struct VirtualDevice;

impl VirtualDevice {
    pub const SUPPORT: Support = Support::NeedsDriver;

    pub fn create() -> anyhow::Result<Self> {
        Ok(Self)
    }
}

/// Install the driver shipped inside the app bundle, if there is one. macOS asks the
/// user for an administrator password.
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
    const SCRIPT: &str = r#"on run argv
        set target to "/Library/Audio/Plug-Ins/HAL/RoomFerry.driver"
        do shell script "rm -rf " & quoted form of target & " && cp -R " & quoted form of (item 1 of argv) & " " & quoted form of target & " && chown -R root:wheel " & quoted form of target & " && killall coreaudiod" with administrator privileges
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

/// Playback devices whose output can be captured, most useful first.
pub fn sources() -> anyhow::Result<Vec<Source>> {
    let mut sources = capture_cpal::outputs()?;
    sources.sort_by_key(order);
    Ok(sources)
}

/// Let the user pick the virtual device as the system output. macOS has no supported
/// API to change the default for them.
pub fn route_system_audio(_source: &Source) -> anyhow::Result<()> {
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.Sound-Settings.extension")
        .spawn()?;
    Ok(())
}
