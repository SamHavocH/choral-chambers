//! Windows backend on WASAPI / Core Audio.
//!
//! - apps: audio sessions (`IAudioSessionManager2`) on every active render
//!   endpoint, grouped by executable file name (`spotify.exe`).
//! - devices: active render endpoints, id = MMDevice endpoint id.
//! - route: the undocumented `IAudioPolicyConfig` (the API behind Settings ›
//!   "App volume and device preferences", also used by EarTrumpet). Its IID
//!   changed in Windows 10 21H2, so both are tried. Windows persists the
//!   choice per app, so `route(app, None)` must be used to undo it.
//! - gain: `ISimpleAudioVolume` on each of the app's sessions.

#![allow(non_snake_case)]

use std::{
    collections::{BTreeMap, HashMap},
    ffi::c_void,
    path::Path,
    sync::{Arc, Mutex},
};

use anyhow::{Context as _, Result, anyhow, bail};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::CloseHandle,
        Media::Audio::*,
        System::{
            Com::{
                CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
                STGM_READ,
                StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
            },
            Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
            WinRT::RoGetActivationFactory,
        },
    },
    core::{GUID, HRESULT, HSTRING, IUnknown, Interface, PWSTR},
};

use crate::{
    App, AudioBackend, Device, DspOutput, Mirror,
    wasapi_mirror::{MirrorThread, SharedDsp},
};

/// Declares one IAudioPolicyConfig variant. The vtable is the same in both;
/// only the IID differs. The first 19 methods are unused here.
macro_rules! policy_config {
    ($name:ident, $iid:literal) => {
        #[windows_core::interface($iid)]
        unsafe trait $name: IUnknown {
            // IInspectable's slots, declared by hand: the interface macro
            // can't derive from IInspectable.
            unsafe fn _GetIids(&self) -> HRESULT;
            unsafe fn _GetRuntimeClassName(&self) -> HRESULT;
            unsafe fn _GetTrustLevel(&self) -> HRESULT;
            unsafe fn _add_CtxVolumeChange(&self) -> HRESULT;
            unsafe fn _remove_CtxVolumeChanged(&self) -> HRESULT;
            unsafe fn _add_RingerVibrateStateChanged(&self) -> HRESULT;
            unsafe fn _remove_RingerVibrateStateChange(&self) -> HRESULT;
            unsafe fn _SetVolumeGroupGainForId(&self) -> HRESULT;
            unsafe fn _GetVolumeGroupGainForId(&self) -> HRESULT;
            unsafe fn _GetActiveVolumeGroupForEndpointId(&self) -> HRESULT;
            unsafe fn _GetVolumeGroupsForEndpoint(&self) -> HRESULT;
            unsafe fn _GetCurrentVolumeContext(&self) -> HRESULT;
            unsafe fn _SetVolumeGroupMuteForId(&self) -> HRESULT;
            unsafe fn _GetVolumeGroupMuteForId(&self) -> HRESULT;
            unsafe fn _SetRingerVibrateState(&self) -> HRESULT;
            unsafe fn _GetRingerVibrateState(&self) -> HRESULT;
            unsafe fn _SetPreferredChatApplication(&self) -> HRESULT;
            unsafe fn _ResetPreferredChatApplication(&self) -> HRESULT;
            unsafe fn _GetPreferredChatApplication(&self) -> HRESULT;
            unsafe fn _GetCurrentChatApplications(&self) -> HRESULT;
            unsafe fn _add_ChatContextChanged(&self) -> HRESULT;
            unsafe fn _remove_ChatContextChanged(&self) -> HRESULT;
            /// `device` is a raw HSTRING (null = clear the preference).
            unsafe fn SetPersistedDefaultAudioEndpoint(
                &self,
                process_id: u32,
                flow: EDataFlow,
                role: ERole,
                device: *mut c_void,
            ) -> HRESULT;
            unsafe fn GetPersistedDefaultAudioEndpoint(
                &self,
                process_id: u32,
                flow: EDataFlow,
                role: ERole,
                device: *mut *mut c_void,
            ) -> HRESULT;
            unsafe fn ClearAllPersistedApplicationDefaultEndpoints(&self) -> HRESULT;
        }
    };
}

policy_config!(IAudioPolicyConfig21H2, "ab3d4648-e242-459f-b02f-541c70306324");
policy_config!(IAudioPolicyConfigDownlevel, "2a59116d-6c4f-45e0-a74f-707e3fef9258");

enum Policy {
    New(IAudioPolicyConfig21H2),
    Old(IAudioPolicyConfigDownlevel),
}

impl Policy {
    fn load() -> Option<Self> {
        let class = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
        unsafe {
            if let Ok(p) = RoGetActivationFactory::<IAudioPolicyConfig21H2>(&class) {
                return Some(Self::New(p));
            }
            RoGetActivationFactory::<IAudioPolicyConfigDownlevel>(&class).ok().map(Self::Old)
        }
    }

    fn set(&self, pid: u32, device: Option<&HSTRING>) -> Result<()> {
        let raw = device.map_or(std::ptr::null_mut(), |h| unsafe {
            std::mem::transmute_copy::<HSTRING, *mut c_void>(h)
        });
        for role in [eMultimedia, eConsole] {
            let hr = unsafe {
                match self {
                    Self::New(p) => p.SetPersistedDefaultAudioEndpoint(pid, eRender, role, raw),
                    Self::Old(p) => p.SetPersistedDefaultAudioEndpoint(pid, eRender, role, raw),
                }
            };
            hr.ok().with_context(|| format!("SetPersistedDefaultAudioEndpoint(pid {pid})"))?;
        }
        Ok(())
    }
}

/// The policy API wants the device interface path, not the bare endpoint id.
fn policy_device_id(endpoint_id: &str) -> HSTRING {
    const DEVINTERFACE_AUDIO_RENDER: &str = "{e6327cad-dcec-4949-ae8a-991e976a79d2}";
    HSTRING::from(format!(r"\\?\SWD#MMDEVAPI#{endpoint_id}#{DEVINTERFACE_AUDIO_RENDER}"))
}

struct Session {
    key: String,
    name: String,
    pid: u32,
    device: String,
    control: IAudioSessionControl2,
}

pub struct WasapiBackend {
    enumerator: IMMDeviceEnumerator,
    policy: Option<Policy>,
    /// Mirrors wanted per app key.
    want: HashMap<String, Vec<Mirror>>,
    /// Running mirrors by (captured process id, target: a device id or DSP key).
    mirrors: HashMap<(u32, String), MirrorThread>,
    /// DSP outputs by key: their device and settings, shared with mirror threads.
    dsp: HashMap<String, (String, SharedDsp)>,
    warnings: Arc<Mutex<Vec<String>>>,
}

impl WasapiBackend {
    pub fn new() -> Result<Self> {
        unsafe {
            // S_FALSE (already initialized) is fine; a different apartment is not.
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().context("CoInitializeEx")?;
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).context("MMDeviceEnumerator")?;
            Ok(Self {
                enumerator,
                policy: Policy::load(),
                want: HashMap::new(),
                mirrors: HashMap::new(),
                dsp: HashMap::new(),
                warnings: Arc::default(),
            })
        }
    }

    fn active_devices(&self) -> Result<Vec<IMMDevice>> {
        unsafe {
            let coll = self.enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            (0..coll.GetCount()?).map(|i| Ok(coll.Item(i)?)).collect()
        }
    }

    fn sessions(&self) -> Result<Vec<Session>> {
        let mut out = Vec::new();
        for dev in self.active_devices()? {
            unsafe {
                let device = pwstr_take(dev.GetId()?)?;
                let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None)?;
                let list = mgr.GetSessionEnumerator()?;
                for i in 0..list.GetCount()? {
                    let ctl = list.GetSession(i)?;
                    if ctl.GetState()? == AudioSessionStateExpired {
                        continue;
                    }
                    let control: IAudioSessionControl2 = ctl.cast()?;
                    if control.IsSystemSoundsSession() == windows::Win32::Foundation::S_OK {
                        continue;
                    }
                    // Fails for sessions spanning several processes; skip those.
                    let Ok(pid) = control.GetProcessId() else { continue };
                    let Some(exe) = exe_path(pid) else { continue };
                    let path = Path::new(&exe);
                    let key = path.file_name().map_or(exe.clone(), |f| f.to_string_lossy().to_lowercase());
                    let name = path.file_stem().map_or(key.clone(), |f| f.to_string_lossy().into_owned());
                    out.push(Session { key, name, pid, device: device.clone(), control });
                }
            }
        }
        Ok(out)
    }

    /// Make the running mirror threads match `want` for the sessions playing now. One
    /// mirror per app and device, capturing the app's first session's process tree
    /// (capturing two processes of one tree would play it twice).
    /// A route or mirror target: a device id, or a DSP output key (its device and settings).
    fn resolve(&self, target: &str) -> (String, Option<SharedDsp>) {
        match self.dsp.get(target) {
            Some((device, shared)) => (device.clone(), Some(shared.clone())),
            None => (target.to_owned(), None),
        }
    }

    fn reconcile_mirrors(&mut self) -> Result<()> {
        let sessions = self.sessions()?;
        let mut wanted: HashMap<(u32, String), f32> = HashMap::new();
        for (app, mirrors) in &self.want {
            let Some(pid) = sessions.iter().find(|s| &s.key == app).map(|s| s.pid) else { continue };
            for m in mirrors {
                wanted.insert((pid, m.device.clone()), m.gain);
            }
        }
        // Stop unwanted ones and ones whose thread ended (it left a warning); the
        // latter restart below only if still wanted, at most once per refresh.
        // A DSP output moved to another device: its threads restart on the new one.
        let resolved: HashMap<String, (String, Option<SharedDsp>)> =
            wanted.keys().map(|(_, t)| (t.clone(), self.resolve(t))).collect();
        self.mirrors.retain(|k, t| {
            wanted.contains_key(k) && !t.is_finished() && resolved.get(&k.1).is_some_and(|(d, _)| d == t.device())
        });
        for ((pid, target), gain) in wanted {
            match self.mirrors.get(&(pid, target.clone())) {
                Some(t) => t.set_gain(gain),
                None => {
                    let (device, dsp) = resolved[&target].clone();
                    let t = MirrorThread::start(pid, device, gain, dsp, self.warnings.clone());
                    self.mirrors.insert((pid, target), t);
                }
            }
        }
        Ok(())
    }

    fn sessions_of(&self, app_key: &str) -> Result<Vec<Session>> {
        let s: Vec<_> = self.sessions()?.into_iter().filter(|s| s.key == app_key).collect();
        if s.is_empty() {
            bail!("no playing app with key {app_key:?}");
        }
        Ok(s)
    }
}

impl AudioBackend for WasapiBackend {
    fn devices(&mut self) -> Result<Vec<Device>> {
        unsafe {
            let default = self
                .enumerator
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .ok()
                .and_then(|d| pwstr_take(d.GetId().ok()?).ok());
            self.active_devices()?
                .into_iter()
                .map(|dev| {
                    let id = pwstr_take(dev.GetId()?)?;
                    let name = friendly_name(&dev).unwrap_or_else(|_| id.clone());
                    Ok(Device { is_default: default.as_deref() == Some(&id), id, name })
                })
                .collect()
        }
    }

    fn apps(&mut self) -> Result<Vec<App>> {
        self.reconcile_mirrors()?;
        let mut apps: BTreeMap<String, App> = BTreeMap::new();
        for s in self.sessions()? {
            let app = apps.entry(s.key.clone()).or_insert_with(|| App {
                key: s.key.clone(),
                name: s.name.clone(),
                streams: 0,
                devices: vec![],
            });
            app.streams += 1;
            if !app.devices.contains(&s.device) {
                app.devices.push(s.device);
            }
        }
        Ok(apps.into_values().collect())
    }

    fn route(&mut self, app_key: &str, device_id: Option<&str>) -> Result<()> {
        // A DSP output's processing can't sit in an app's own path on Windows (that needs
        // a driver); the app goes straight to the output's device.
        let device = device_id.map(|t| self.resolve(t).0);
        let device_id = device.as_deref();
        if let Some(dev) = device_id {
            if !self.devices()?.iter().any(|d| d.id == dev) {
                bail!("no output device {dev:?}");
            }
        }
        let policy = self.policy.as_ref().ok_or_else(|| {
            anyhow!("per-app routing is not available on this Windows build (IAudioPolicyConfig missing)")
        })?;
        let target = device_id.map(policy_device_id);
        let mut pids: Vec<u32> = self.sessions_of(app_key)?.iter().map(|s| s.pid).collect();
        pids.sort_unstable();
        pids.dedup();
        for pid in pids {
            policy.set(pid, target.as_ref())?;
        }
        Ok(())
    }

    fn set_gain(&mut self, app_key: &str, gain: f32) -> Result<()> {
        let gain = gain.clamp(0.0, 1.0);
        for s in self.sessions_of(app_key)? {
            unsafe {
                let vol: ISimpleAudioVolume = s.control.cast()?;
                vol.SetMasterVolume(gain, &GUID::zeroed())?;
            }
        }
        Ok(())
    }

    fn set_mirrors(&mut self, app_key: &str, mirrors: &[Mirror]) -> Result<()> {
        if mirrors.is_empty() {
            self.want.remove(app_key);
        } else {
            self.want.insert(app_key.to_owned(), mirrors.to_vec());
        }
        self.reconcile_mirrors()
    }

    fn set_dsp(&mut self, outputs: &[DspOutput]) -> Result<()> {
        let mut next = HashMap::new();
        for o in outputs.iter().cloned().map(DspOutput::clamped) {
            // Keep the shared settings of an output that stays, so its threads follow.
            let shared = self.dsp.remove(&o.key).map(|(_, s)| s).unwrap_or_default();
            if let Ok(mut s) = shared.lock() {
                *s = (o.eq_db, o.delay_ms);
            }
            next.insert(o.key, (o.device, shared));
        }
        self.dsp = next;
        self.reconcile_mirrors()
    }

    fn dsp_on_routes(&self) -> bool {
        false
    }

    fn take_warnings(&mut self) -> Vec<String> {
        self.warnings.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default()
    }
}

/// Copy a COM-allocated wide string and free it.
unsafe fn pwstr_take(p: PWSTR) -> Result<String> {
    unsafe {
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as *const c_void));
        Ok(s?)
    }
}

unsafe fn friendly_name(dev: &IMMDevice) -> Result<String> {
    unsafe {
        let store = dev.OpenPropertyStore(STGM_READ)?;
        let mut pv = store.GetValue(&PKEY_Device_FriendlyName)?;
        let s = PropVariantToStringAlloc(&pv).map(|p| pwstr_take(p));
        let _ = PropVariantClear(&mut pv);
        s?
    }
}

fn exe_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}
