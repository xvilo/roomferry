//! Capture through cpal, which Windows (WASAPI loopback) and macOS (Core Audio) share.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::Context;
use cpal::{
    ErrorKind, SampleFormat, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use crossbeam_channel::Sender;

#[cfg(not(feature = "app-store"))]
use crate::device::kind_of;
use crate::{Packet, Source};

/// Id of the output the system plays to.
pub fn default_output() -> Option<String> {
    let device = cpal::default_host().default_output_device()?;
    Some(device.id().ok()?.to_string())
}

/// Whether the system lists a device with this id.
#[cfg(target_os = "macos")]
pub fn exists(id: &str) -> bool {
    id.parse()
        .is_ok_and(|id| cpal::default_host().device_by_id(&id).is_some())
}

/// Playback devices whose output can be captured, in the order the system lists them.
#[cfg(not(feature = "app-store"))]
pub fn outputs() -> anyhow::Result<Vec<Source>> {
    let devices = cpal::default_host().output_devices()?;
    Ok(devices
        .filter_map(|device| {
            let name = device.description().ok()?.name().to_owned();
            Some(Source {
                id: device.id().ok()?.to_string(),
                kind: kind_of(&name),
                name,
            })
        })
        .collect())
}

/// Runs until the returned stream is dropped. The flag is set when it fails before that.
/// `source` is a concrete device; [`crate::Stream`] resolves [`crate::Kind::System`].
pub fn capture(
    source: &Source,
    tx: Sender<Packet>,
) -> anyhow::Result<(Arc<AtomicBool>, cpal::Stream)> {
    let device = cpal::default_host()
        .device_by_id(&source.id.parse().context("bad device id")?)
        .with_context(|| format!("{} is not available", source.name))?;
    // A playback-only device is captured in loopback mode.
    let config = if device.supports_input() {
        device.default_input_config()
    } else {
        device.default_output_config()
    }?;
    let format = config.sample_format();
    let config: StreamConfig = config.into();
    let (rate, channels) = (config.sample_rate, config.channels as usize);
    log::info!(
        "capturing {} at {rate} Hz, {channels} channels",
        source.name
    );
    let failed = Arc::new(AtomicBool::new(false));
    let on_error = {
        let failed = failed.clone();
        move |e: cpal::Error| {
            log::warn!("capture: {e}");
            if !matches!(e.kind(), ErrorKind::Xrun | ErrorKind::RealtimeDenied) {
                failed.store(true, Ordering::Relaxed);
            }
        }
    };
    macro_rules! build {
        ($t:ty, $to_f32:expr) => {
            device.build_input_stream(
                config,
                move |data: &[$t], _: &_| {
                    let _ = tx.send(Packet {
                        samples: data.iter().map($to_f32).collect(),
                        rate,
                        channels,
                    });
                },
                on_error,
                None,
            )
        };
    }
    let stream = match format {
        SampleFormat::F32 => build!(f32, |s| *s),
        SampleFormat::I16 => build!(i16, |s| *s as f32 / 32768.0),
        SampleFormat::I32 => build!(i32, |s| *s as f32 / 2_147_483_648.0),
        other => anyhow::bail!("{} uses an unsupported format ({other})", source.name),
    }
    .with_context(|| format!("could not capture {}", source.name))?;
    stream.play()?;
    Ok((failed, stream))
}
