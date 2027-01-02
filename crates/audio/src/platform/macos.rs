//! macOS: Core Audio capture. From 14.2 all sound can be captured as it is; before that it
//! takes a virtual device, for which RoomFerry has its own driver.

#[path = "macos_tap.rs"]
mod tap;
#[cfg(not(feature = "app-store"))]
#[path = "macos_virtual.rs"]
mod virtual_device;

use crossbeam_channel::Sender;

use self::tap::Tap;
pub use crate::capture_cpal::default_output;
use crate::{Capture, Kind, Packet, Source, Support, capture_cpal, device::order};

#[cfg(feature = "app-store")]
pub use self::no_virtual_device::{install_driver, route_system_audio};
#[cfg(not(feature = "app-store"))]
pub use self::virtual_device::{install_driver, route_system_audio};

/// The App Store doesn't allow drivers, and the tap does without.
#[cfg(feature = "app-store")]
mod no_virtual_device {
    use crate::{DriverInstall, Source};

    pub fn list() -> anyhow::Result<Vec<Source>> {
        Ok(Vec::new())
    }

    pub fn install_driver() -> anyhow::Result<DriverInstall> {
        Ok(DriverInstall::NotAvailable)
    }

    pub fn route_system_audio(_source: &Source) -> anyhow::Result<()> {
        Ok(())
    }
}
#[cfg(feature = "app-store")]
use self::no_virtual_device as virtual_device;

/// The stream stops before the tap it reads goes away.
pub struct Guard {
    _stream: cpal::Stream,
    _tap: Option<Tap>,
}

/// The virtual device is a driver, so there is nothing to create here.
pub struct VirtualDevice;

impl VirtualDevice {
    pub fn support() -> Support {
        if cfg!(feature = "app-store") {
            Support::BuiltIn
        } else if tap::supported() {
            Support::Optional
        } else {
            Support::NeedsDriver
        }
    }

    pub fn create() -> anyhow::Result<Self> {
        Ok(Self)
    }
}

/// What can be captured, most useful first.
pub fn sources() -> anyhow::Result<Vec<Source>> {
    let mut sources = virtual_device::list()?;
    if tap::supported() {
        sources.push(Source {
            id: "system".into(),
            name: "This computer's sound".into(),
            kind: Kind::System,
        });
    }
    sources.sort_by_key(order);
    Ok(sources)
}

/// Sound sent to a virtual device isn't heard on this computer to begin with.
pub fn can_mute(kind: Kind) -> bool {
    kind == Kind::System
}

pub(crate) fn capture(
    source: &Source,
    mute_here: bool,
    tx: Sender<Packet>,
) -> anyhow::Result<Capture> {
    let (tap, source) = if source.kind == Kind::System {
        let tap = Tap::create(mute_here)?;
        let source = Source {
            id: tap.id(),
            ..source.clone()
        };
        (Some(tap), source)
    } else {
        (None, source.clone())
    };
    let (failed, stream) = capture_cpal::capture(&source, tx)?;
    Ok(Capture {
        failed,
        _guard: Guard {
            _stream: stream,
            _tap: tap,
        },
    })
}
