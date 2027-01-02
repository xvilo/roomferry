//! macOS: Core Audio capture. From 14.2 all sound can be captured as it is; before that it
//! takes a virtual device, for which RoomFerry has its own driver.

#[path = "macos_tap.rs"]
mod tap;

use std::{ffi::c_void, ptr::NonNull};

use anyhow::Context;
use crossbeam_channel::Sender;
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectID, AudioObjectPropertyAddress,
    AudioObjectPropertySelector, kAudioDevicePropertyTransportType,
    kAudioDeviceTransportTypeVirtual, kAudioHardwarePropertyTranslateUIDToDevice,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject,
};
use objc2_core_foundation::CFString;

use self::tap::Tap;
pub use crate::capture_cpal::default_output;
use crate::{Capture, DriverInstall, Kind, Packet, Source, Support, capture_cpal, device::order};

/// The stream stops before the tap it reads goes away.
pub struct Guard {
    _stream: cpal::Stream,
    _tap: Option<Tap>,
}

/// The virtual device is a driver, so there is nothing to create here.
pub struct VirtualDevice;

impl VirtualDevice {
    pub fn support() -> Support {
        if tap::supported() {
            Support::Optional
        } else {
            Support::NeedsDriver
        }
    }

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

/// What can be captured, most useful first. Real outputs are not in the list: macOS only
/// gives their sound through the tap, which covers all of them.
pub fn sources() -> anyhow::Result<Vec<Source>> {
    let mut sources = capture_cpal::outputs()?;
    sources.retain(|s| s.kind == Kind::Virtual || is_virtual(&s.id));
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

/// Let the user pick the virtual device as the system output. macOS has no supported
/// API to change the default for them.
pub fn route_system_audio(_source: &Source) -> anyhow::Result<()> {
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.Sound-Settings.extension")
        .spawn()?;
    Ok(())
}

/// Whether software made the device with this cpal id, whatever its name is.
fn is_virtual(id: &str) -> bool {
    let Some(uid) = id.strip_prefix("coreaudio:") else {
        return false;
    };
    let uid = CFString::from_str(uid);
    let uid: *const CFString = &*uid;
    // SAFETY: this property takes a CFString and gives an object id.
    let device: Option<AudioObjectID> = unsafe {
        property(
            kAudioObjectSystemObject as AudioObjectID,
            kAudioHardwarePropertyTranslateUIDToDevice,
            size_of_val(&uid) as u32,
            (&raw const uid).cast(),
        )
    };
    // SAFETY: this property takes nothing and gives a number.
    let transport: Option<u32> = device.and_then(|device| unsafe {
        property(
            device,
            kAudioDevicePropertyTransportType,
            0,
            std::ptr::null(),
        )
    });
    transport == Some(kAudioDeviceTransportTypeVirtual)
}

/// # Safety
/// `qualifier` and its size must be what the property `selector` asks for, and the
/// property must be a 32-bit number.
unsafe fn property(
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
    qualifier_size: u32,
    qualifier: *const c_void,
) -> Option<u32> {
    let address = AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let (mut value, mut size) = (0u32, size_of::<u32>() as u32);
    // SAFETY: the pointers are to locals of the sizes given; the caller vouches for the rest.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            qualifier_size,
            qualifier,
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    (status == 0).then_some(value)
}
