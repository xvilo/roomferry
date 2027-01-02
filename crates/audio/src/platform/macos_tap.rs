//! Captures everything the Mac plays without a driver, through a Core Audio process tap.
//!
//! cpal has a tap too, but can't silence the Mac with it, and records the microphone of
//! an output that has one.

use std::{
    ptr::NonNull,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use anyhow::ensure;
use objc2::{AnyThread, available, rc::Retained, runtime::AnyObject};
use objc2_core_audio::{
    AudioHardwareCreateAggregateDevice, AudioHardwareCreateProcessTap,
    AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap, AudioObjectID,
    CATapDescription, CATapMuteBehavior, kAudioAggregateDeviceIsPrivateKey,
    kAudioAggregateDeviceNameKey, kAudioAggregateDeviceTapAutoStartKey,
    kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey, kAudioSubTapDriftCompensationKey,
    kAudioSubTapUIDKey,
};
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

/// Whether this macOS has process taps.
pub fn supported() -> bool {
    available!(macos = 14.2)
}

/// A device that carries the sound of all apps. It exists until dropped and only this
/// process sees it.
pub struct Tap {
    tap: AudioObjectID,
    device: AudioObjectID,
    uid: String,
}

impl Tap {
    /// With `mute`, the Mac is silent for as long as the device is being read. macOS
    /// undoes that by itself when this process ends, however it ends.
    pub fn create(mute: bool) -> anyhow::Result<Self> {
        static CREATED: AtomicU32 = AtomicU32::new(0);
        ensure!(supported(), "this needs macOS 14.2 or later");
        // SAFETY: the initialiser takes object ids as numbers; an empty list excludes nothing.
        let description = unsafe {
            CATapDescription::initStereoGlobalTapButExcludeProcesses(
                CATapDescription::alloc(),
                &NSArray::new(),
            )
        };
        // SAFETY: plain setters and a getter on an object that was just made.
        let tap_uid = unsafe {
            description.setName(&NSString::from_str("RoomFerry"));
            description.setPrivate(true);
            description.setMuteBehavior(if mute {
                CATapMuteBehavior::MutedWhenTapped
            } else {
                CATapMuteBehavior::Unmuted
            });
            description.UUID().UUIDString()
        };
        let uid = format!(
            "app.roomferry.tap.{}.{}",
            std::process::id(),
            CREATED.fetch_add(1, Ordering::Relaxed)
        );
        let mut created = Self {
            tap: 0,
            device: 0,
            uid,
        };
        // SAFETY: the pointer is to a field that outlives the call.
        let status = unsafe { AudioHardwareCreateProcessTap(Some(&description), &mut created.tap) };
        ensure!(status == 0, "could not capture this Mac's sound ({status})");
        let settings = settings(&created.uid, &tap_uid);
        // SAFETY: NSDictionary and CFDictionary are toll-free bridged, and the contents are
        // what the keys ask for. The pointer is to a field that outlives the call.
        let status = unsafe {
            let settings = &*Retained::as_ptr(&settings).cast::<CFDictionary>();
            AudioHardwareCreateAggregateDevice(settings, NonNull::from(&mut created.device))
        };
        ensure!(status == 0, "could not capture this Mac's sound ({status})");
        created.wait_until_listed();
        Ok(created)
    }

    /// The device's id as cpal writes it.
    pub fn id(&self) -> String {
        format!("coreaudio:{}", self.uid)
    }

    /// Core Audio may announce a new device a moment after making it.
    fn wait_until_listed(&self) {
        for _ in 0..20 {
            if crate::capture_cpal::exists(&self.id()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: plain calls with the ids that Core Audio gave. 0 was never made.
        unsafe {
            if self.device != 0 {
                AudioHardwareDestroyAggregateDevice(self.device);
            }
            if self.tap != 0 {
                AudioHardwareDestroyProcessTap(self.tap);
            }
        }
    }
}

/// Describes a private aggregate device `uid` that contains only the tap `tap_uid`.
fn settings(uid: &str, tap_uid: &NSString) -> Retained<NSDictionary<NSString, AnyObject>> {
    let key = |key: &std::ffi::CStr| NSString::from_str(&key.to_string_lossy());
    let yes = NSNumber::new_bool(true);
    let tap = NSDictionary::<NSString, AnyObject>::from_slices(
        &[
            &*key(kAudioSubTapUIDKey),
            &*key(kAudioSubTapDriftCompensationKey),
        ],
        &[tap_uid.as_ref(), yes.as_ref()],
    );
    NSDictionary::from_slices(
        &[
            &*key(kAudioAggregateDeviceNameKey),
            &*key(kAudioAggregateDeviceUIDKey),
            &*key(kAudioAggregateDeviceIsPrivateKey),
            &*key(kAudioAggregateDeviceTapAutoStartKey),
            &*key(kAudioAggregateDeviceTapListKey),
        ],
        &[
            NSString::from_str("RoomFerry capture").as_ref(),
            NSString::from_str(uid).as_ref(),
            yes.as_ref(),
            yes.as_ref(),
            NSArray::from_slice(&[&*tap]).as_ref(),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs no permission: without it macOS still makes the device, but it stays silent.
    #[test]
    fn a_tap_is_a_device_until_dropped() {
        if !supported() {
            return;
        }
        for mute in [false, true] {
            let tap = Tap::create(mute).unwrap();
            let id = tap.id();
            assert!(crate::capture_cpal::exists(&id));
            drop(tap);
            // Removing it can take a moment as well.
            let gone = (0..40).any(|_| {
                std::thread::sleep(Duration::from_millis(25));
                !crate::capture_cpal::exists(&id)
            });
            assert!(gone);
        }
    }
}
