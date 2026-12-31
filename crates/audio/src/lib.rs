//! Captures system audio from a virtual device and serves it as a live WAV stream.

#[cfg(any(windows, target_os = "macos"))]
mod capture_cpal;
#[cfg(target_os = "linux")]
mod capture_pulse;
mod convert;
mod device;
mod server;
mod stream;

pub use device::{Source, Support, prefer, setup_url};
pub use server::Server;
pub use stream::Stream;

#[cfg(any(windows, target_os = "macos"))]
use capture_cpal as platform;
#[cfg(target_os = "linux")]
use capture_pulse as platform;

pub use platform::{VirtualDevice, install_driver, route_system_audio, sources};

/// Everything is streamed as 48 kHz 16-bit stereo, which all Sonos players accept.
pub const RATE: u32 = 48_000;
pub(crate) const FRAME_BYTES: usize = 4;

/// Interleaved samples as delivered by the OS.
pub(crate) type Packet = Vec<f32>;

/// A running OS capture. Dropping it stops the capture.
pub(crate) struct Capture {
    pub rate: u32,
    pub channels: usize,
    pub failed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub _guard: platform::Guard,
}
