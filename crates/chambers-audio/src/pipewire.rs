//! Linux backend on PipeWire.
//!
//! - apps: nodes with `media.class = Stream/Output/Audio`, grouped by
//!   `application.process.binary` (falls back to `application.name`).
//! - devices: nodes with `media.class = Audio/Sink`, id = `node.name`.
//! - route: `target.object` on the "default" metadata (what `pactl
//!   move-sink-input` does), so WirePlumber relinks the stream.
//! - gain: the stream node's `Props:volume`, which multiplies with the
//!   per-channel volumes other mixers (pavucontrol) set, so we don't fight them.
//! - mirrors: one `libpipewire-module-loopback` per (stream, device), loaded in
//!   this process. Its capture side targets the app's stream (WirePlumber links
//!   the stream's output to it as well as to its own sink) and its playback side
//!   targets the mirror device; the mirror's gain is the playback node's
//!   `Props:volume`. They live as long as this process.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    ffi::CString,
    ptr::NonNull,
    rc::Rc,
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow, bail};
use pipewire as pw;
use pw::{permissions::PermissionFlags, registry::GlobalObject, spa, types::ObjectType};

use crate::{App, AudioBackend, Device, Mirror};

/// `node.name` prefix of the loopback nodes this backend makes, so they never
/// show up as apps.
const MIRROR_PREFIX: &str = "choral-chambers.mirror.";

#[derive(Clone)]
struct Global {
    id: u32,
    type_: ObjectType,
    version: u32,
    permissions: PermissionFlags,
    props: HashMap<String, String>,
}

impl Global {
    fn prop(&self, k: &str) -> Option<&str> {
        self.props.get(k).map(String::as_str)
    }
    fn class(&self) -> Option<&str> {
        self.prop("media.class")
    }
    fn as_object(&self) -> GlobalObject<&'static spa::utils::dict::DictRef> {
        GlobalObject {
            id: self.id,
            permissions: self.permissions,
            type_: self.type_.clone(),
            version: self.version,
            props: None,
        }
    }
}

type Globals = Rc<RefCell<BTreeMap<u32, Global>>>;
type MetaProps = Rc<RefCell<HashMap<(u32, String), String>>>;

/// A running loopback copying one stream to one device.
struct Loopback {
    module: NonNull<pw::sys::pw_impl_module>,
    /// `node.name` of its playback node (where the mirror's gain goes).
    play_name: String,
    /// The gain last set on the playback node; `None` until its node showed up.
    applied: Option<f32>,
}

pub struct PwBackend {
    /// Mirrors wanted per app key.
    want: HashMap<String, Vec<Mirror>>,
    /// Running loopbacks by (stream node id, device node.name).
    loops: HashMap<(u32, String), Loopback>,
    next_loop: u32,
    warnings: Vec<String>,
    // Field order is drop order: proxies and listeners before the core,
    // the core before the context, the context before the loop. Loopback
    // modules are destroyed in `Drop`, before any of these.
    metadata: Option<(pw::metadata::Metadata, pw::metadata::MetadataListener)>,
    _reg_listener: pw::registry::Listener,
    registry: pw::registry::RegistryRc,
    core: pw::core::CoreRc,
    context: pw::context::ContextRc,
    mainloop: pw::main_loop::MainLoopRc,
    globals: Globals,
    meta_props: MetaProps,
}

impl PwBackend {
    pub fn new() -> Result<Self> {
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None).context("PipeWire main loop")?;
        let context = pw::context::ContextRc::new(&mainloop, None).context("PipeWire context")?;
        let core = context
            .connect_rc(None)
            .context("connecting to PipeWire (is it running?)")?;
        let registry = core.get_registry_rc().context("PipeWire registry")?;

        let globals: Globals = Rc::default();
        let (g_add, g_rm) = (globals.clone(), globals.clone());
        let reg_listener = registry
            .add_listener_local()
            .global(move |obj| {
                let props = obj
                    .props
                    .map(|d| d.iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect())
                    .unwrap_or_default();
                g_add.borrow_mut().insert(
                    obj.id,
                    Global {
                        id: obj.id,
                        type_: obj.type_.clone(),
                        version: obj.version,
                        permissions: obj.permissions,
                        props,
                    },
                );
            })
            .global_remove(move |id| {
                g_rm.borrow_mut().remove(&id);
            })
            .register();

        let mut this = Self {
            want: HashMap::new(),
            loops: HashMap::new(),
            next_loop: 0,
            warnings: Vec::new(),
            metadata: None,
            _reg_listener: reg_listener,
            registry,
            core,
            context,
            mainloop,
            globals,
            meta_props: Rc::default(),
        };
        this.roundtrip()?;
        this.bind_default_metadata()?;
        Ok(this)
    }

    /// Process events until the server has answered everything sent so far.
    fn roundtrip(&self) -> Result<()> {
        let done = Rc::new(Cell::new(false));
        let pending = self.core.sync(0).context("PipeWire sync")?;
        let (d, ml) = (done.clone(), self.mainloop.clone());
        let _l = self
            .core
            .add_listener_local()
            .done(move |id, seq| {
                if id == pw::core::PW_ID_CORE && seq == pending {
                    d.set(true);
                    ml.quit();
                }
            })
            .register();
        while !done.get() {
            self.mainloop.run();
        }
        Ok(())
    }

    fn bind_default_metadata(&mut self) -> Result<()> {
        let g = self
            .globals
            .borrow()
            .values()
            .find(|g| g.type_ == ObjectType::Metadata && g.prop("metadata.name") == Some("default"))
            .cloned()
            .ok_or_else(|| anyhow!("PipeWire has no \"default\" metadata (is WirePlumber running?)"))?;
        let md: pw::metadata::Metadata = self.registry.bind(&g.as_object())?;
        let props = self.meta_props.clone();
        let listener = md
            .add_listener_local()
            .property(move |subject, key, _type, value| {
                if let Some(key) = key {
                    let mut p = props.borrow_mut();
                    match value {
                        Some(v) => p.insert((subject, key.to_owned()), v.to_owned()),
                        None => p.remove(&(subject, key.to_owned())),
                    };
                }
                0
            })
            .register();
        self.metadata = Some((md, listener));
        self.roundtrip()
    }

    fn sinks(&self) -> Vec<Global> {
        let g = self.globals.borrow();
        g.values().filter(|g| g.class() == Some("Audio/Sink")).cloned().collect()
    }

    /// Apps' playback streams, without the loopbacks this backend made.
    fn streams(&self) -> Vec<Global> {
        let g = self.globals.borrow();
        g.values()
            .filter(|g| g.class() == Some("Stream/Output/Audio"))
            .filter(|g| !g.prop("node.name").is_some_and(|n| n.starts_with(MIRROR_PREFIX)))
            .cloned()
            .collect()
    }

    fn streams_of(&self, app_key: &str) -> Result<Vec<Global>> {
        let s: Vec<_> = self.streams().into_iter().filter(|g| app_key_of(g) == app_key).collect();
        if s.is_empty() {
            bail!("no playing app with key {app_key:?}");
        }
        Ok(s)
    }

    fn default_sink_name(&self) -> Option<String> {
        let p = self.meta_props.borrow();
        let v = p.get(&(0, "default.audio.sink".into()))?;
        // value looks like {"name":"alsa_output..."}
        let rest = v.split("\"name\"").nth(1)?;
        let start = rest.find('"')? + 1;
        let end = start + rest[start..].find('"')?;
        Some(rest[start..end].to_owned())
    }

    /// Set `Props:volume` on each node (bound for the call; the roundtrip flushes it).
    fn set_volume(&self, nodes: &[Global], gain: f32) -> Result<()> {
        let value = spa::pod::Value::Object(spa::pod::Object {
            type_: spa::sys::SPA_TYPE_OBJECT_Props,
            id: spa::sys::SPA_PARAM_Props,
            properties: vec![spa::pod::Property {
                key: spa::sys::SPA_PROP_volume,
                flags: spa::pod::PropertyFlags::empty(),
                value: spa::pod::Value::Float(gain.clamp(0.0, 1.0)),
            }],
        });
        let bytes = spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &value)
            .map_err(|e| anyhow!("building volume pod: {e:?}"))?
            .0
            .into_inner();
        let pod = spa::pod::Pod::from_bytes(&bytes).ok_or_else(|| anyhow!("invalid volume pod"))?;
        // Keep proxies alive until the roundtrip has flushed the calls.
        let mut bound = Vec::new();
        for n in nodes {
            let node: pw::node::Node = self.registry.bind(&n.as_object())?;
            node.set_param(spa::param::ParamType::Props, 0, pod);
            bound.push(node);
        }
        self.roundtrip()
    }

    /// Make the running loopbacks match `want` for the streams playing now.
    fn reconcile_mirrors(&mut self) -> Result<()> {
        let sinks: HashMap<String, Global> = self
            .sinks()
            .into_iter()
            .filter_map(|g| Some((g.prop("node.name")?.to_owned(), g)))
            .collect();
        // (stream id, device) → (stream serial, gain)
        let mut wanted: HashMap<(u32, String), (String, f32)> = HashMap::new();
        for s in self.streams() {
            let Some(mirrors) = self.want.get(&app_key_of(&s)) else { continue };
            let Some(serial) = s.prop("object.serial") else { continue };
            for m in mirrors.iter().filter(|m| sinks.contains_key(&m.device)) {
                wanted.insert((s.id, m.device.clone()), (serial.to_owned(), m.gain));
            }
        }

        let stale: Vec<_> = self.loops.keys().filter(|k| !wanted.contains_key(*k)).cloned().collect();
        for k in stale {
            if let Some(l) = self.loops.remove(&k) {
                // SAFETY: loaded by pw_context_load_module on this thread and destroyed once.
                unsafe { pw::sys::pw_impl_module_destroy(l.module.as_ptr()) };
            }
        }

        let mut created = false;
        for ((stream, device), (serial, _)) in &wanted {
            if self.loops.contains_key(&(*stream, device.clone())) {
                continue;
            }
            let name = format!("{MIRROR_PREFIX}{}", self.next_loop);
            self.next_loop += 1;
            // SPA JSON. node.name and object.serial values are plain tokens; quote them anyway.
            let args = format!(
                "{{ node.description = \"Choral Chambers mirror\" \
                   capture.props = {{ node.name = \"{name}.capture\" target.object = \"{serial}\" \
                                      node.passive = true node.dont-reconnect = true }} \
                   playback.props = {{ node.name = \"{name}\" target.object = \"{device}\" \
                                       node.dont-reconnect = true }} }}"
            );
            let module = CString::new("libpipewire-module-loopback").expect("no NUL");
            let args = CString::new(args).map_err(|_| anyhow!("device name with a NUL byte"))?;
            // SAFETY: the context outlives the module (destroyed in reconcile or Drop).
            let raw = unsafe {
                pw::sys::pw_context_load_module(
                    self.context.as_raw_ptr(),
                    module.as_ptr(),
                    args.as_ptr(),
                    std::ptr::null_mut(),
                )
            };
            match NonNull::new(raw) {
                Some(module) => {
                    self.loops.insert((*stream, device.clone()), Loopback { module, play_name: name, applied: None });
                    created = true;
                }
                None => self.warnings.push(format!(
                    "Não foi possível tocar em mais uma saída ({device}): o PipeWire recusou o loopback."
                )),
            }
        }
        if created {
            // Let the new nodes appear before setting their volume.
            self.roundtrip()?;
        }

        let by_name: HashMap<String, Global> = self
            .globals
            .borrow()
            .values()
            .filter_map(|g| Some((g.prop("node.name")?.to_owned(), g.clone())))
            .collect();
        let mut pending: Vec<(Global, f32, (u32, String))> = Vec::new();
        for (k, l) in &self.loops {
            let gain = wanted[k].1;
            if l.applied != Some(gain) {
                if let Some(node) = by_name.get(&l.play_name) {
                    pending.push((node.clone(), gain, k.clone()));
                }
            }
        }
        for (node, gain, k) in pending {
            self.set_volume(std::slice::from_ref(&node), gain)?;
            if let Some(l) = self.loops.get_mut(&k) {
                l.applied = Some(gain);
            }
        }
        Ok(())
    }
}

impl Drop for PwBackend {
    fn drop(&mut self) {
        for (_, l) in self.loops.drain() {
            // SAFETY: each module is destroyed exactly once, before the context.
            unsafe { pw::sys::pw_impl_module_destroy(l.module.as_ptr()) };
        }
    }
}

fn app_key_of(g: &Global) -> String {
    g.prop("application.process.binary")
        .or_else(|| g.prop("application.name"))
        .or_else(|| g.prop("node.name"))
        .unwrap_or("unknown")
        .to_owned()
}

impl AudioBackend for PwBackend {
    fn devices(&mut self) -> Result<Vec<Device>> {
        self.roundtrip()?;
        let default = self.default_sink_name();
        Ok(self
            .sinks()
            .into_iter()
            .filter_map(|g| {
                let id = g.prop("node.name")?.to_owned();
                let name = g
                    .prop("node.description")
                    .or_else(|| g.prop("node.nick"))
                    .unwrap_or(&id)
                    .to_owned();
                Some(Device { is_default: default.as_deref() == Some(&id), id, name })
            })
            .collect())
    }

    fn apps(&mut self) -> Result<Vec<App>> {
        self.roundtrip()?;
        self.reconcile_mirrors()?;
        let globals = self.globals.borrow();
        // stream node id -> sink node.name, via links.
        let mut linked: HashMap<u32, Vec<String>> = HashMap::new();
        for l in globals.values().filter(|g| g.type_ == ObjectType::Link) {
            let (Some(out), Some(inp)) = (l.prop("link.output.node"), l.prop("link.input.node")) else {
                continue;
            };
            let (Ok(out), Ok(inp)) = (out.parse::<u32>(), inp.parse::<u32>()) else { continue };
            if let Some(sink) = globals.get(&inp).filter(|g| g.class() == Some("Audio/Sink")) {
                if let Some(name) = sink.prop("node.name") {
                    let v = linked.entry(out).or_default();
                    if !v.iter().any(|n| n == name) {
                        v.push(name.to_owned());
                    }
                }
            }
        }
        drop(globals);

        let mut apps: BTreeMap<String, App> = BTreeMap::new();
        for s in self.streams() {
            let key = app_key_of(&s);
            let app = apps.entry(key.clone()).or_insert_with(|| App {
                name: s.prop("application.name").unwrap_or(&key).to_owned(),
                key,
                streams: 0,
                devices: vec![],
            });
            app.streams += 1;
            for d in linked.remove(&s.id).unwrap_or_default() {
                if !app.devices.contains(&d) {
                    app.devices.push(d);
                }
            }
        }
        Ok(apps.into_values().collect())
    }

    fn route(&mut self, app_key: &str, device_id: Option<&str>) -> Result<()> {
        self.roundtrip()?;
        let target = match device_id {
            Some(dev) => {
                let sink = self
                    .sinks()
                    .into_iter()
                    .find(|g| g.prop("node.name") == Some(dev))
                    .ok_or_else(|| anyhow!("no output device {dev:?}"))?;
                Some(
                    sink.prop("object.serial")
                        .ok_or_else(|| anyhow!("device {dev:?} has no object.serial"))?
                        .to_owned(),
                )
            }
            None => None,
        };
        let (md, _) = self.metadata.as_ref().ok_or_else(|| anyhow!("no default metadata"))?;
        for s in self.streams_of(app_key)? {
            match &target {
                Some(serial) => md.set_property(s.id, "target.object", Some("Spa:Id"), Some(serial)),
                None => md.set_property(s.id, "target.object", None, None),
            }
        }
        self.roundtrip()
    }

    fn set_gain(&mut self, app_key: &str, gain: f32) -> Result<()> {
        self.roundtrip()?;
        let streams = self.streams_of(app_key)?;
        self.set_volume(&streams, gain)
    }

    fn set_mirrors(&mut self, app_key: &str, mirrors: &[Mirror]) -> Result<()> {
        if mirrors.is_empty() {
            self.want.remove(app_key);
        } else {
            self.want.insert(app_key.to_owned(), mirrors.to_vec());
        }
        self.roundtrip()?;
        self.reconcile_mirrors()
    }

    fn pump(&mut self, timeout: Duration) {
        self.mainloop.loop_().iterate(pw::loop_::Timeout::Finite(timeout));
    }

    fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }
}
