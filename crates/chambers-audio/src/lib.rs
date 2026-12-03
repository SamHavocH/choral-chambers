//! Choral Chambers audio backends: list playback apps and output devices, move an app
//! to a device, and set a per-app gain (used for per-output volume).
//!
//! The same model runs on every platform: an output lane is a hardware
//! device, routing moves the app's streams to that device, and the lane's
//! volume is applied as a gain on each app inside it.
//!
//! An app can also be *mirrored* to more devices: its own output stays where
//! it is, and a copy of its sound plays on each mirror device at that mirror's
//! gain (PipeWire: a loopback per stream; Windows: process loopback capture
//! rendered on the device).

use std::time::Duration;

use anyhow::Result;

pub mod dsp;
pub use dsp::DspOutput;

#[cfg(target_os = "linux")]
mod pipewire;
#[cfg(windows)]
mod wasapi;
#[cfg(windows)]
mod wasapi_mirror;

/// A playback output device (sink / render endpoint).
#[derive(Debug, Clone)]
pub struct Device {
    /// Stable id: PipeWire `node.name`, or the Windows MMDevice endpoint id.
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// A playing application. Several streams/sessions of the same app are
/// grouped under one key (the executable or application name).
#[derive(Debug, Clone)]
pub struct App {
    /// Grouping key, e.g. `firefox` or `spotify.exe`. Used by rules.
    pub key: String,
    /// Human name to show in the UI.
    pub name: String,
    /// Number of streams/sessions grouped here.
    pub streams: usize,
    /// Device ids the app's streams are currently on (empty if unknown).
    pub devices: Vec<String>,
}

/// One extra device an app also plays on, at its own gain (0.0..=1.0).
#[derive(Debug, Clone, PartialEq)]
pub struct Mirror {
    pub device: String,
    pub gain: f32,
}

pub trait AudioBackend {
    fn devices(&mut self) -> Result<Vec<Device>>;
    /// The playing apps. Also keeps mirrors in step with the apps' current
    /// streams (a stream that started gets its mirrors, one that ended loses them).
    fn apps(&mut self) -> Result<Vec<App>>;
    /// Send every stream of `app_key` to `device_id`; `None` gives the app
    /// back to the system default.
    fn route(&mut self, app_key: &str, device_id: Option<&str>) -> Result<()>;
    /// Gain in 0.0..=1.0 applied to every stream of `app_key`.
    fn set_gain(&mut self, app_key: &str, gain: f32) -> Result<()>;
    /// Also play `app_key` on each mirror's device at its gain. Replaces the app's
    /// previous mirrors; an empty slice stops them. Remembered while the app isn't
    /// playing, and applied when it plays again.
    fn set_mirrors(&mut self, app_key: &str, mirrors: &[Mirror]) -> Result<()>;
    /// The outputs with an equalizer or delay. Replaces the previous set. A route
    /// or mirror whose device id is a [`DspOutput::key`] plays through that output's
    /// processing on its device (Windows: mirrors only; a route to it goes straight
    /// to the device). Call it before routing to a new key.
    fn set_dsp(&mut self, outputs: &[DspOutput]) -> Result<()>;
    /// Whether routes (not only mirrors) to a DSP output get its processing.
    fn dsp_on_routes(&self) -> bool {
        true
    }
    /// Background work for up to `timeout` (PipeWire runs its loop here).
    fn pump(&mut self, timeout: Duration) {
        std::thread::sleep(timeout);
    }
    /// Problems found off the call path (a mirror that failed to start), oldest first.
    fn take_warnings(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// Open the backend for the current platform.
pub fn open() -> Result<Box<dyn AudioBackend>> {
    #[cfg(target_os = "linux")]
    return Ok(Box::new(pipewire::PwBackend::new()?));
    #[cfg(windows)]
    return Ok(Box::new(wasapi::WasapiBackend::new()?));
    #[allow(unreachable_code)]
    Err(anyhow::anyhow!("no audio backend for this platform yet"))
}
