//! Captures system audio from a virtual device and serves it as a live WAV stream.

#[cfg(any(windows, target_os = "macos"))]
mod capture_cpal;
#[cfg(target_os = "linux")]
mod capture_pulse;
mod convert;
mod device;
#[cfg(windows)]
mod mute;
mod server;
mod stream;

pub use device::{DriverInstall, Kind, Source, Support, prefer, setup_url};
pub use server::Server;
pub use stream::Stream;

#[cfg(any(windows, target_os = "macos"))]
use capture_cpal as platform;
#[cfg(target_os = "linux")]
use capture_pulse as platform;

pub use platform::{VirtualDevice, default_output, install_driver, route_system_audio, sources};

/// Whether this computer can be silenced while its sound is still captured.
pub const CAN_MUTE: bool = cfg!(windows);

/// Undo a mute that an earlier run could not, because it was killed.
pub fn recover_mute() {
    #[cfg(windows)]
    mute::recover();
}

/// Everything is streamed as 48 kHz 16-bit stereo, which all Sonos players accept.
pub const RATE: u32 = 48_000;
pub(crate) const FRAME_BYTES: usize = 4;

/// Interleaved samples as delivered by the OS.
pub(crate) struct Packet {
    pub samples: Vec<f32>,
    pub rate: u32,
    pub channels: usize,
}

/// A running OS capture. Dropping it stops the capture.
pub(crate) struct Capture {
    pub failed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub _guard: platform::Guard,
}
