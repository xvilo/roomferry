//! Windows: WASAPI loopback capture. All sound can be captured without a virtual
//! device; VB-CABLE can be added as one.

use crossbeam_channel::Sender;

pub use crate::capture_cpal::default_output;
use crate::{Capture, DriverInstall, Kind, Packet, Source, Support, capture_cpal, device::order};

pub type Guard = cpal::Stream;

/// The virtual device is a driver, so there is nothing to create here.
pub struct VirtualDevice;

impl VirtualDevice {
    pub fn support() -> Support {
        Support::Optional
    }

    pub fn create() -> anyhow::Result<Self> {
        Ok(Self)
    }
}

/// Download VB-CABLE from its maker and run its installer, which shows the licence.
/// Windows asks for administrator rights.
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

/// Every real output can be muted while its sound is still captured.
pub fn can_mute(kind: Kind) -> bool {
    kind != Kind::Virtual
}

/// [`crate::Stream`] does the muting, which is separate from the capture here.
pub(crate) fn capture(
    source: &Source,
    _mute_here: bool,
    tx: Sender<Packet>,
) -> anyhow::Result<Capture> {
    let (failed, stream) = capture_cpal::capture(source, tx)?;
    Ok(Capture {
        failed,
        _guard: stream,
    })
}

/// Playback devices whose output can be captured, most useful first.
pub fn sources() -> anyhow::Result<Vec<Source>> {
    let mut sources = capture_cpal::outputs()?;
    sources.push(Source {
        id: "system".into(),
        name: "This computer's sound".into(),
        kind: Kind::System,
    });
    sources.sort_by_key(order);
    Ok(sources)
}

/// Let the user pick the virtual device as the system output. Windows has no
/// supported API to change the default for them.
pub fn route_system_audio(_source: &Source) -> anyhow::Result<()> {
    std::process::Command::new("explorer.exe")
        .arg("ms-settings:sound")
        .spawn()?;
    Ok(())
}

#[cfg(test)]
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
