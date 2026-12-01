//! Linux backend on PipeWire.
//!
//! - apps: nodes with `media.class = Stream/Output/Audio`, grouped by
//!   `application.process.binary` (falls back to `application.name`).
//! - devices: nodes with `media.class = Audio/Sink`, id = `node.name`.
//! - route: `target.object` on the "default" metadata (what `pactl
//!   move-sink-input` does), so WirePlumber relinks the stream.
//! - gain: the stream node's `Props:volume`, which multiplies with the
//!   per-channel volumes other mixers (pavucontrol) set, so we don't fight them.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

use anyhow::{Context as _, Result, anyhow, bail};
use pipewire as pw;
use pw::{permissions::PermissionFlags, registry::GlobalObject, spa, types::ObjectType};

use crate::{App, AudioBackend, Device};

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

pub struct PwBackend {
    // Field order is drop order: proxies and listeners before the core,
    // the core before the context, the context before the loop.
    metadata: Option<(pw::metadata::Metadata, pw::metadata::MetadataListener)>,
    _reg_listener: pw::registry::Listener,
    registry: pw::registry::RegistryRc,
    core: pw::core::CoreRc,
    _context: pw::context::ContextRc,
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
            metadata: None,
            _reg_listener: reg_listener,
            registry,
            core,
            _context: context,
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

    fn streams(&self) -> Vec<Global> {
        let g = self.globals.borrow();
        g.values().filter(|g| g.class() == Some("Stream/Output/Audio")).cloned().collect()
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
        let gain = gain.clamp(0.0, 1.0);
        let value = spa::pod::Value::Object(spa::pod::Object {
            type_: spa::sys::SPA_TYPE_OBJECT_Props,
            id: spa::sys::SPA_PARAM_Props,
            properties: vec![spa::pod::Property {
                key: spa::sys::SPA_PROP_volume,
                flags: spa::pod::PropertyFlags::empty(),
                value: spa::pod::Value::Float(gain),
            }],
        });
        let bytes = spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &value)
            .map_err(|e| anyhow!("building volume pod: {e:?}"))?
            .0
            .into_inner();
        let pod = spa::pod::Pod::from_bytes(&bytes).ok_or_else(|| anyhow!("invalid volume pod"))?;
        // Keep proxies alive until the roundtrip has flushed the calls.
        let mut nodes = Vec::new();
        for s in self.streams_of(app_key)? {
            let node: pw::node::Node = self.registry.bind(&s.as_object())?;
            node.set_param(spa::param::ParamType::Props, 0, pod);
            nodes.push(node);
        }
        self.roundtrip()
    }
}
