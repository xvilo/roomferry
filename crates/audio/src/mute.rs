//! Silences an output on this computer. WASAPI loopback taps the sound before the
//! endpoint's mute, so it can still be captured in full.

use std::{path::PathBuf, ptr};

use anyhow::Context;
use windows::{
    Win32::{
        Media::Audio::{Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator},
        System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
    },
    core::HSTRING,
};

/// Holds the id of the device we muted, for when we are killed before unmuting it.
fn marker() -> PathBuf {
    std::env::temp_dir().join("roomferry-muted")
}

/// `id` is a cpal device id: "wasapi:" and the endpoint id.
fn endpoint(id: &str) -> anyhow::Result<IAudioEndpointVolume> {
    let id = id.strip_prefix("wasapi:").context("not a WASAPI device")?;
    // SAFETY: plain COM calls. COM may already be initialised on this thread, in
    // either mode; both work for these objects.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        Ok(devices
            .GetDevice(&HSTRING::from(id))?
            .Activate(CLSCTX_ALL, None)?)
    }
}

pub fn is_muted(id: &str) -> anyhow::Result<bool> {
    // SAFETY: see `endpoint`.
    Ok(unsafe { endpoint(id)?.GetMute()? }.as_bool())
}

fn set(id: &str, muted: bool) -> anyhow::Result<()> {
    // SAFETY: see `endpoint`.
    unsafe { endpoint(id)?.SetMute(muted, ptr::null())? };
    Ok(())
}

/// Keeps an output muted until dropped. Leaves one that already was muted alone.
pub struct Mute(Option<String>);

impl Mute {
    pub fn new(id: &str) -> anyhow::Result<Self> {
        if is_muted(id)? {
            return Ok(Self(None));
        }
        std::fs::write(marker(), id)?;
        set(id, true)?;
        Ok(Self(Some(id.to_owned())))
    }
}

impl Drop for Mute {
    fn drop(&mut self) {
        if let Some(id) = &self.0 {
            match set(id, false) {
                Ok(()) => drop(std::fs::remove_file(marker())),
                // Unplugged, most likely. The marker lets the next start try again.
                Err(e) => log::warn!("could not unmute: {e}"),
            }
        }
    }
}

pub fn recover() {
    if let Ok(id) = std::fs::read_to_string(marker()) {
        log::info!("unmuting an output left muted by an earlier run");
        drop(Mute(Some(id)));
    }
}
