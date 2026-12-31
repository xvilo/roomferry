//! A Core Audio HAL plug-in (AudioServerPlugIn) with one stereo device, "RoomFerry".
//! Whatever apps play to its output can be read back from its input.
//!
//! coreaudiod loads the bundle from /Library/Audio/Plug-Ins/HAL. [`properties`] and
//! [`ring`] hold the logic and are tested on every OS; [`plugin`] is the C interface.

pub mod properties;
pub mod ring;

#[cfg(target_os = "macos")]
mod plugin;

pub const RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
/// Frames between the zero timestamps that define the device clock.
pub const PERIOD: u32 = 16_384;

pub const PLUGIN: u32 = 1;
pub const DEVICE: u32 = 2;
pub const INPUT: u32 = 3;
pub const OUTPUT: u32 = 4;
