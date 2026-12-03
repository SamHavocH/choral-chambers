//! Windows mirrors: a copy of one process's audio played on another device.
//!
//! Each mirror is a thread that captures the process with WASAPI process
//! loopback (`VAD\Process_Loopback`, Windows 10 2004 / build 19041 or later),
//! and renders what it captures on the mirror device at the mirror's gain,
//! through a small queue that never holds more than ~100 ms.

#![allow(non_snake_case)]

use std::{
    collections::VecDeque,
    mem::ManuallyDrop,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow};

use crate::dsp::Processor;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
        Media::Audio::*,
        System::{
            Com::{
                BLOB, CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
                StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0},
            },
            Threading::{CreateEventW, WaitForSingleObject},
            Variant::VT_BLOB,
        },
    },
    core::{HRESULT, HSTRING, IUnknown, Interface, Ref, implement},
};

const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
/// The queue between capture and render holds at most this much audio.
const MAX_QUEUE: usize = (RATE as usize / 10) * CHANNELS as usize;

/// An output's equalizer gains (dB) and delay (ms), shared with the threads that play it.
pub type SharedDsp = Arc<Mutex<([f32; 5], f32)>>;

/// A running mirror. Dropping it stops the thread.
pub struct MirrorThread {
    device: String,
    gain: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MirrorThread {
    /// Start copying `pid`'s audio to the render endpoint `device`, through `dsp` if
    /// given. Problems are pushed to `warnings` from the thread.
    pub fn start(
        pid: u32,
        device: String,
        gain: f32,
        dsp: Option<SharedDsp>,
        warnings: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        let gain = Arc::new(AtomicU32::new(gain.to_bits()));
        let stop = Arc::new(AtomicBool::new(false));
        let (g, s, d) = (gain.clone(), stop.clone(), device.clone());
        let thread = std::thread::Builder::new()
            .name(format!("chambers-mirror-{pid}"))
            .spawn(move || {
                if let Err(e) = run(pid, &d, &g, dsp.as_ref(), &s) {
                    if let Ok(mut w) = warnings.lock() {
                        w.push(format!("Não foi possível tocar em mais uma saída: {e:#}"));
                    }
                }
            })
            .ok();
        Self { device, gain, stop, thread }
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    pub fn set_gain(&self, gain: f32) {
        self.gain.store(gain.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }
}

impl Drop for MirrorThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Completion callback for `ActivateAudioInterfaceAsync`: just says it finished.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(Mutex<Option<mpsc::Sender<()>>>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(&self, _op: Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        if let Some(tx) = self.0.lock().ok().and_then(|mut t| t.take()) {
            let _ = tx.send(());
        }
        Ok(())
    }
}

fn format() -> WAVEFORMATEX {
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    let block = CHANNELS * 4;
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
        nChannels: CHANNELS,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * block as u32,
        nBlockAlign: block,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

/// An `IAudioClient` capturing everything process `pid` (and its children) plays.
fn process_loopback_client(pid: u32) -> Result<IAudioClient> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    let blob = PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: (&raw mut params).cast(),
                    },
                },
            }),
        },
    };
    let (tx, rx) = mpsc::channel();
    let handler: IActivateAudioInterfaceCompletionHandler = Activated(Mutex::new(Some(tx))).into();
    // SAFETY: `params` and `blob` outlive the call; the operation copies the blob.
    let op = unsafe {
        ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&blob), &handler)
    }
    .context("process loopback needs Windows 10 2004 or later")?;
    rx.recv_timeout(Duration::from_secs(5)).map_err(|_| anyhow!("process loopback didn't activate"))?;
    let mut hr = HRESULT(0);
    let mut iface: Option<IUnknown> = None;
    unsafe { op.GetActivateResult(&mut hr, &mut iface) }?;
    hr.ok().context("activating process loopback")?;
    Ok(iface.ok_or_else(|| anyhow!("process loopback gave no interface"))?.cast()?)
}

struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn run(pid: u32, device: &str, gain: &AtomicU32, dsp: Option<&SharedDsp>, stop: &AtomicBool) -> Result<()> {
    let mut processor = dsp.map(|_| Processor::new(RATE, CHANNELS as usize));
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().context("CoInitializeEx")?;
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _com = Com;
    let fmt = format();

    let capture = process_loopback_client(pid)?;
    let ready = Event(unsafe { CreateEventW(None, false, false, None) }?);
    unsafe {
        capture
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                200 * 10_000,
                0,
                &fmt,
                None,
            )
            .context("starting the capture")?;
        capture.SetEventHandle(ready.0)?;
    }
    let capture_client: IAudioCaptureClient = unsafe { capture.GetService() }?;

    let enumerator: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
    let endpoint = unsafe { enumerator.GetDevice(&HSTRING::from(device)) }.context("mirror device is gone")?;
    let render: IAudioClient = unsafe { endpoint.Activate(CLSCTX_ALL, None) }?;
    unsafe {
        render
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                100 * 10_000,
                0,
                &fmt,
                None,
            )
            .context("opening the mirror device")?;
    }
    let render_client: IAudioRenderClient = unsafe { render.GetService() }?;
    let render_frames = unsafe { render.GetBufferSize() }?;

    unsafe {
        capture.Start()?;
        render.Start()?;
    }
    let mut queue: VecDeque<f32> = VecDeque::with_capacity(MAX_QUEUE * 2);
    let ch = CHANNELS as usize;

    while !stop.load(Ordering::Relaxed) {
        if unsafe { WaitForSingleObject(ready.0, 100) } != WAIT_OBJECT_0 {
            continue;
        }
        // Drain every captured packet.
        while unsafe { capture_client.GetNextPacketSize() }? > 0 {
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            unsafe { capture_client.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }?;
            let n = frames as usize * ch;
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                queue.extend(std::iter::repeat_n(0.0, n));
            } else {
                // SAFETY: WASAPI hands `frames` frames of the format we asked for.
                let samples = unsafe { std::slice::from_raw_parts(data as *const f32, n) };
                queue.extend(samples);
            }
            unsafe { capture_client.ReleaseBuffer(frames) }?;
        }
        // Never fall more than MAX_QUEUE behind: drop the oldest audio.
        if queue.len() > MAX_QUEUE {
            let extra = (queue.len() - MAX_QUEUE) / ch * ch;
            queue.drain(..extra);
        }
        // Render what fits.
        let padding = unsafe { render.GetCurrentPadding() }?;
        let room = render_frames.saturating_sub(padding) as usize;
        let frames = room.min(queue.len() / ch);
        if frames > 0 {
            let g = f32::from_bits(gain.load(Ordering::Relaxed));
            let out = unsafe { render_client.GetBuffer(frames as u32) }?;
            // SAFETY: GetBuffer returned room for `frames` frames of our format.
            let out = unsafe { std::slice::from_raw_parts_mut(out as *mut f32, frames * ch) };
            for (o, s) in out.iter_mut().zip(queue.drain(..frames * ch)) {
                *o = s;
            }
            if let (Some(p), Some(shared)) = (processor.as_mut(), dsp) {
                // Never wait on the UI thread here: keep the last settings if it holds the lock.
                if let Ok(settings) = shared.try_lock() {
                    p.set(settings.0, settings.1);
                }
                p.process(out);
            }
            for o in out.iter_mut() {
                *o *= g;
            }
            unsafe { render_client.ReleaseBuffer(frames as u32, 0) }?;
        }
    }
    unsafe {
        let _ = capture.Stop();
        let _ = render.Stop();
    }
    Ok(())
}
