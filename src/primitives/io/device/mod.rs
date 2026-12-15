//! Real audio devices via `cpal` (feature `devices`).
//!
//! * [`output_devices`] / [`OutputStream`] / [`run_engine`] — playback.
//! * [`input_devices`] / [`InputStream`] / [`run_capture`] — capture.
//!   [`run_capture`] fills a queue from [`crate::primitives::io::capture`].
//!
//! The callback thread is marked real-time with `superb::primitives::realtime::thread::enter_rt`.
//! Sample format conversion uses `cpal`'s `FromSample` (no allocation). Scratch
//! [`PlanarBuffer`]s are allocated when the stream opens and reused every
//! callback; active frames are adjusted with `set_frames`.
//!
//! # MIDI / capture clocks
//!
//! Output callbacks receive a `BlockStart`: cpal's
//! `OutputCallbackInfo::timestamp().callback`, which stamps MIDI, and
//! `.playback`, where the block meets the converter (see
//! [`OutputStream::open_timed`]). Input callbacks stamp blocks with
//! `InputCallbackInfo::timestamp().capture` — the ADC capture instant — via
//! [`InputStream::open_timed`]. A recording lines the two up, so the
//! buffers in and out fall out of where a take lands. cpal stream clocks and midir's connection clock
//! are different epochs; see the crate docs for the MIDI caveat.

use crate::primitives::buffers::PlanarBuffer;
use crate::primitives::{Result, SuperbError};
use cpal::traits::DeviceTrait;
use cpal::{FromSample, Sample};

mod input;
mod output;

pub use input::{input_devices, run_capture, InputConfig, InputStream};
pub use output::{output_devices, run_engine, OutputConfig, OutputStream};

/// Which audio device, as the host names it for good: the backend's own
/// device id (a CoreAudio UID, a WASAPI endpoint id, an ALSA PCM name), not
/// its display name, which two devices can share and a driver update can
/// change. Save it (`to_string`, `From<String>`) to open the same device
/// next time.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(String);

impl DeviceId {
    /// The id as the host wrote it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for DeviceId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

impl From<&str> for DeviceId {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

/// The id of `device`: the host's own, or, for a host that has none, its
/// name behind `name:`.
pub(crate) fn device_id(device: &cpal::Device) -> DeviceId {
    match device.id() {
        Ok(id) => DeviceId(id.to_string()),
        Err(_) => DeviceId(format!(
            "name:{}",
            device
                .description()
                .map(|d| d.name().to_owned())
                .unwrap_or_default()
        )),
    }
}

/// The device among `devices` whose id is `id`.
pub(crate) fn find_device(
    mut devices: impl Iterator<Item = cpal::Device>,
    id: &DeviceId,
) -> Result<cpal::Device> {
    devices
        .find(|d| device_id(d) == *id)
        .ok_or_else(|| SuperbError::DeviceNotFound {
            name: id.to_string(),
        })
}

/// Description of an input or output device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    /// The device's stable id (pass to [`OutputConfig::device`] /
    /// [`InputConfig::device`]).
    pub id: DeviceId,
    /// Human readable device name, for showing.
    pub name: String,
    /// `true` for the host's default device of that direction.
    pub is_default: bool,
    /// Highest channel count any supported config advertises (0 if unknown).
    pub max_channels: usize,
}

/// Microseconds since the stream's epoch for a cpal `StreamInstant`
/// (saturating at `u64::MAX`).
pub(crate) fn stream_instant_us(instant: cpal::StreamInstant) -> u64 {
    (instant.as_nanos() / 1_000).min(u64::MAX as u128) as u64
}

/// Shared validation for stream configs.
pub(crate) fn validate_io_config(
    channels: usize,
    max_block_frames: usize,
    what: &'static str,
) -> Result<()> {
    if channels == 0 || max_block_frames == 0 {
        return Err(SuperbError::InvalidArgument { what });
    }
    Ok(())
}

/// Copies interleaved device samples into a planar scratch (no allocation).
pub(crate) fn deinterleave_from_device<T>(data: &[T], channels: usize, planar: &mut PlanarBuffer)
where
    T: Sample,
    f32: FromSample<T>,
{
    let frames = planar.frames();
    debug_assert_eq!(data.len(), frames * channels);
    for ch in 0..channels {
        let plane = planar.channel_mut(ch);
        for (frame, sample) in plane.iter_mut().enumerate() {
            *sample = data[frame * channels + ch].to_sample::<f32>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cpal stream instant is microseconds, and interleaved device
    /// samples land in planar channel order.
    #[test]
    fn example() {
        assert_eq!(
            stream_instant_us(cpal::StreamInstant::from_micros(1_234_567)),
            1_234_567
        );
        assert_eq!(stream_instant_us(cpal::StreamInstant::from_nanos(2_500)), 2);
        assert_eq!(stream_instant_us(cpal::StreamInstant::new(0, 0)), 0);
        let interleaved = [0.0f32, 1.0, 2.0, 3.0, 4.0, 5.0];
        let mut planar = PlanarBuffer::new(2, 3);
        deinterleave_from_device(&interleaved, 2, &mut planar);
        assert_eq!(planar.channel(0), &[0.0, 2.0, 4.0]);
        assert_eq!(planar.channel(1), &[1.0, 3.0, 5.0]);
    }

    #[test]
    fn stream_instant_converts_to_microseconds() {
        assert_eq!(
            stream_instant_us(cpal::StreamInstant::from_micros(1_234_567)),
            1_234_567
        );
        assert_eq!(stream_instant_us(cpal::StreamInstant::from_nanos(2_500)), 2);
        assert_eq!(stream_instant_us(cpal::StreamInstant::new(0, 0)), 0);
    }

    #[test]
    fn deinterleave_from_device_matches_planar_layout() {
        let interleaved = [0.0f32, 1.0, 2.0, 3.0, 4.0, 5.0];
        let mut planar = PlanarBuffer::new(2, 3);
        deinterleave_from_device(&interleaved, 2, &mut planar);
        assert_eq!(planar.channel(0), &[0.0, 2.0, 4.0]);
        assert_eq!(planar.channel(1), &[1.0, 3.0, 5.0]);
    }
}
