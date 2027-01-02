//! Captures system audio from a virtual device and serves it as a live WAV stream.

#[cfg(any(windows, target_os = "macos"))]
mod capture_cpal;
mod convert;
mod device;
#[cfg(windows)]
mod mute;
#[cfg_attr(windows, path = "platform/windows.rs")]
#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]
#[cfg_attr(target_os = "linux", path = "platform/linux.rs")]
mod platform;
mod server;
mod stream;

pub use device::{DriverInstall, Kind, Source, Support, prefer, setup_url};
pub use server::Server;
pub use stream::Stream;

/// [`can_mute`] tells whether this computer can be silenced while its sound is still
/// captured from a source of that kind.
pub use platform::{
    VirtualDevice, can_mute, default_output, install_driver, route_system_audio, sources,
};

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
