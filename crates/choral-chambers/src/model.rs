//! App state and the routing rules. No UI and no audio calls here: changes go
//! out as [`Cmd`]s to the audio worker, so this is testable headless.
//!
//! An app plays on one or more outputs. The first is its *main* output: the
//! app itself is routed there and that output's volume is the app's gain. The
//! others are *echoes*: a copy of its sound plays there at that output's volume.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::mpsc::Sender,
};

use chambers_audio::{App, Device, DspOutput, Mirror, dsp};
use serde::{Deserialize, Serialize};

pub const MAX_LANES: usize = 4;

/// Whether an app's own (main) audio gets its output's equalizer and delay. On
/// Windows only echoes do: putting processing in an app's path needs a driver.
pub const DSP_ON_ROUTES: bool = !cfg!(windows);

/// Work for the audio thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// Send every stream of `app` to `device` (`None`: back to the system default).
    Route { app: String, device: Option<String> },
    /// Per-app gain, 0..=1: how an output's volume reaches the apps inside it.
    Gain { app: String, gain: f32 },
    /// The app's echoes: where else it plays, each at its output's volume.
    Mirrors { app: String, mirrors: Vec<Mirror> },
    /// Every output with an equalizer or delay. Runs before routes that use them.
    Dsp(Vec<DspOutput>),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Lane {
    pub id: u32,
    /// Device id (PipeWire `node.name` / Windows endpoint id).
    pub device: Option<String>,
    pub volume: f32,
    /// Equalizer band gains, dB ([`dsp::BANDS`] order).
    #[serde(default)]
    pub eq: [f32; 5],
    /// Delay, ms, to line this output up with slower ones.
    #[serde(default)]
    pub delay_ms: f32,
}

impl Lane {
    pub fn new(id: u32, device: Option<String>, volume: f32) -> Self {
        Self { id, device, volume, eq: [0.0; 5], delay_ms: 0.0 }
    }

    /// The equalizer or delay changes the sound.
    pub fn dsp_active(&self) -> bool {
        dsp::is_active(&self.eq, self.delay_ms)
    }

    /// What routes and echoes to this output name: its DSP output when it processes
    /// the sound, else its device.
    pub fn target(&self) -> Option<String> {
        let device = self.device.clone()?;
        Some(if self.dsp_active() { dsp_key(self.id) } else { device })
    }

    /// Where an app routed here plays from the system's point of view.
    fn route_target(&self) -> Option<String> {
        if DSP_ON_ROUTES { self.target() } else { self.device.clone() }
    }
}

/// The DSP output key (PipeWire: the virtual sink's `node.name`) for a lane.
pub fn dsp_key(lane: u32) -> String {
    format!("choral-chambers.lane.{lane}")
}

/// Where a dragged app can land. Attached to drop zones with `El::data`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Lane(u32),
    Sources,
}

#[derive(Debug, Clone)]
pub struct DragState {
    pub app: String,
    /// The output the chip was dragged out of (`None`: from Sources).
    pub from: Option<u32>,
    /// Pointer in window points.
    pub x: f32,
    pub y: f32,
    pub start: (f32, f32),
    /// Where the chip was grabbed, from its top-left.
    pub grab: (f32, f32),
    pub w: f32,
    /// Past the slop: the ghost shows and drops count.
    pub active: bool,
    pub over: Option<Target>,
    /// Ctrl (Cmd on macOS) is held: dropping on an output adds it instead of moving.
    pub copy: bool,
}

/// One app's outputs in settings. Older settings saved a single lane id.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
enum SavedRoute {
    Many(Vec<u32>),
    One(u32),
}

/// What survives a restart.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Saved {
    pub lanes: Vec<Lane>,
    /// App key → its output lane ids, main output first.
    routes: BTreeMap<String, SavedRoute>,
}

#[derive(Default)]
pub struct State {
    pub devices: Vec<Device>,
    pub apps: Vec<App>,
    pub lanes: Vec<Lane>,
    /// App key → its output lane ids, main output first. Never empty.
    pub routes: BTreeMap<String, Vec<u32>>,
    pub drag: Option<DragState>,
    /// Lane whose device picker is open.
    pub open_picker: Option<u32>,
    /// Lane whose equalizer and delay panel is open.
    pub tuning: Option<u32>,
    /// Context menu open: for which app, on its chip in which output (`None`: in
    /// Sources), and where.
    pub menu: Option<(String, Option<u32>, rune::PointerPress)>,
    pub status: Option<String>,
    /// False until the first snapshot arrives from the audio thread.
    pub connected: bool,
    /// The serif font is registered (first frame).
    pub fonts_ready: bool,
    /// Stream count per app at the last snapshot, to re-send gain and echoes to new streams.
    seen_streams: HashMap<String, usize>,
    cmds: Option<Sender<Cmd>>,
    /// Commands sent with no audio thread (headless runs and tests).
    pub outbox: Vec<Cmd>,
    /// Where to save; `None` in tests and headless runs.
    save_path: Option<PathBuf>,
}

impl State {
    /// Startup state: the saved lanes and rules, or one empty output.
    pub fn load() -> Self {
        let path = config_path();
        let saved: Saved = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut s = Self { save_path: path, ..Self::default() };
        s.restore(saved);
        if s.lanes.is_empty() {
            s.add_lane();
        }
        s
    }

    fn restore(&mut self, saved: Saved) {
        self.lanes = saved.lanes;
        self.lanes.truncate(MAX_LANES);
        self.routes = saved
            .routes
            .into_iter()
            .filter_map(|(app, r)| {
                let mut ids = match r {
                    SavedRoute::Many(v) => v,
                    SavedRoute::One(id) => vec![id],
                };
                ids.retain(|id| self.lanes.iter().any(|l| l.id == *id));
                dedup_keep_order(&mut ids);
                (!ids.is_empty()).then_some((app, ids))
            })
            .collect();
    }

    fn saved(&self) -> Saved {
        Saved {
            lanes: self.lanes.clone(),
            routes: self.routes.iter().map(|(a, ids)| (a.clone(), SavedRoute::Many(ids.clone()))).collect(),
        }
    }

    /// The audio thread is ready: first set up the outputs' processing, so routes to it land.
    pub fn connect(&mut self, tx: Sender<Cmd>) {
        self.cmds = Some(tx);
        self.send_dsp();
    }

    /// Every output whose equalizer or delay is in use.
    pub fn dsp_outputs(&self) -> Vec<DspOutput> {
        self.lanes
            .iter()
            .filter(|l| l.dsp_active())
            .filter_map(|l| {
                Some(DspOutput { key: dsp_key(l.id), device: l.device.clone()?, eq_db: l.eq, delay_ms: l.delay_ms })
            })
            .collect()
    }

    fn send_dsp(&mut self) {
        let outputs = self.dsp_outputs();
        self.send(Cmd::Dsp(outputs));
    }

    /// Re-send where the lane's apps and echoes play (its target changed).
    fn retarget(&mut self, lane: u32) {
        let (main, echo) = self.split_by_role(lane);
        let target = self.lane(lane).and_then(Lane::route_target);
        for app in main {
            self.send(Cmd::Route { app, device: target.clone() });
        }
        for app in echo {
            self.send_mirrors(&app);
        }
    }

    fn send(&mut self, cmd: Cmd) {
        match &self.cmds {
            Some(tx) => {
                let _ = tx.send(cmd);
            }
            None => self.outbox.push(cmd),
        }
    }

    fn save(&self) {
        let Some(path) = &self.save_path else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(&self.saved()) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn lane(&self, id: u32) -> Option<&Lane> {
        self.lanes.iter().find(|l| l.id == id)
    }

    pub fn lane_index(&self, id: u32) -> Option<usize> {
        self.lanes.iter().position(|l| l.id == id)
    }

    /// The app's outputs, main first (empty: it plays on the system default).
    pub fn lanes_of(&self, app: &str) -> Vec<u32> {
        self.routes
            .get(app)
            .map(|ids| ids.iter().copied().filter(|id| self.lane(*id).is_some()).collect())
            .unwrap_or_default()
    }

    /// The app's main output.
    pub fn main_lane(&self, app: &str) -> Option<u32> {
        self.lanes_of(app).first().copied()
    }

    /// The app plays in `lane` as an echo (a copy), not as its main output.
    pub fn is_echo(&self, app: &str, lane: u32) -> bool {
        let lanes = self.lanes_of(app);
        lanes.first() != Some(&lane) && lanes.contains(&lane)
    }

    pub fn device(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == id)
    }

    /// Apps playing in `lane`, as main output or echo.
    pub fn apps_in(&self, lane: u32) -> impl Iterator<Item = &App> {
        self.apps.iter().filter(move |a| self.lanes_of(&a.key).contains(&lane))
    }

    pub fn can_add_lane(&self) -> bool {
        self.lanes.len() < MAX_LANES
    }

    pub fn add_lane(&mut self) {
        if !self.can_add_lane() {
            return;
        }
        let id = self.lanes.iter().map(|l| l.id + 1).max().unwrap_or(1);
        // Start on the first device no other output uses.
        let device = self
            .devices
            .iter()
            .find(|d| !self.lanes.iter().any(|l| l.device.as_deref() == Some(&d.id)))
            .map(|d| d.id.clone());
        self.lanes.push(Lane::new(id, device, 1.0));
        self.save();
    }

    /// Remove an output; each of its apps leaves it (one that played only there goes
    /// back to the system default).
    pub fn remove_lane(&mut self, id: u32) {
        let apps: Vec<String> =
            self.routes.iter().filter(|(_, ids)| ids.contains(&id)).map(|(a, _)| a.clone()).collect();
        for app in apps {
            self.place(&app, Some(id), None, false);
        }
        let had_dsp = self.lane(id).is_some_and(Lane::dsp_active);
        self.lanes.retain(|l| l.id != id);
        if self.open_picker == Some(id) {
            self.open_picker = None;
        }
        if self.tuning == Some(id) {
            self.tuning = None;
        }
        if had_dsp {
            self.send_dsp();
        }
        self.save();
    }

    /// Move or copy `app` between outputs.
    ///
    /// - to an output, `copy` false: it leaves `from` and plays in `to` (from Sources:
    ///   it starts playing in `to`).
    /// - to an output, `copy` true: it also plays in `to` (an echo, or its main
    ///   output if it played nowhere yet).
    /// - to `None` (Sources): it leaves `from`.
    pub fn place(&mut self, app: &str, from: Option<u32>, to: Option<u32>, copy: bool) {
        let old = self.lanes_of(app);
        let mut new = old.clone();
        let add = |new: &mut Vec<u32>, t: u32| {
            if !new.contains(&t) {
                new.push(t);
            }
        };
        match (from, to.filter(|id| self.lane(*id).is_some())) {
            (None, Some(t)) => add(&mut new, t),
            (Some(_), Some(t)) if copy => add(&mut new, t),
            (Some(f), Some(t)) => match new.iter().position(|id| *id == f) {
                Some(i) if !new.contains(&t) => new[i] = t,
                Some(i) if f != t => {
                    new.remove(i);
                }
                Some(_) => {}
                None if !new.contains(&t) => new.push(t),
                None => {}
            },
            (Some(f), None) => new.retain(|id| *id != f),
            (None, None) => {}
        }
        self.commit(app, old, new);
    }

    /// Add `lane` to the app's outputs, or take it out if it's there (the context menu).
    pub fn toggle(&mut self, app: &str, lane: u32) {
        if self.lanes_of(app).contains(&lane) {
            self.place(app, Some(lane), None, false);
        } else {
            self.place(app, None, Some(lane), true);
        }
    }

    /// Take the app out of every output: back to the system default.
    pub fn clear(&mut self, app: &str) {
        let old = self.lanes_of(app);
        self.commit(app, old, Vec::new());
    }

    /// Store the app's new outputs and tell the audio thread what changed.
    fn commit(&mut self, app: &str, old: Vec<u32>, new: Vec<u32>) {
        if old == new {
            return;
        }
        if new.is_empty() {
            self.routes.remove(app);
        } else {
            self.routes.insert(app.to_owned(), new.clone());
        }
        if old.first() != new.first() {
            let main = new.first().and_then(|id| self.lane(*id)).cloned();
            match main {
                Some(l) => {
                    if let Some(target) = l.route_target() {
                        self.send(Cmd::Route { app: app.into(), device: Some(target) });
                    }
                    self.send(Cmd::Gain { app: app.into(), gain: l.volume });
                }
                None => {
                    self.send(Cmd::Route { app: app.into(), device: None });
                    self.send(Cmd::Gain { app: app.into(), gain: 1.0 });
                }
            }
        }
        if old.get(1..).unwrap_or_default() != new.get(1..).unwrap_or_default() {
            self.send_mirrors(app);
        }
        self.save();
    }

    /// The app's echoes as the audio thread wants them.
    fn mirrors_of(&self, app: &str) -> Vec<Mirror> {
        self.lanes_of(app)
            .iter()
            .skip(1)
            .filter_map(|id| self.lane(*id))
            .filter_map(|l| Some(Mirror { device: l.target()?, gain: l.volume }))
            .collect()
    }

    fn send_mirrors(&mut self, app: &str) {
        let mirrors = self.mirrors_of(app);
        self.send(Cmd::Mirrors { app: app.into(), mirrors });
    }

    /// Apps with `lane` as main output, and apps echoing in it.
    fn split_by_role(&self, lane: u32) -> (Vec<String>, Vec<String>) {
        let mut main = Vec::new();
        let mut echo = Vec::new();
        for (app, ids) in &self.routes {
            if ids.first() == Some(&lane) {
                main.push(app.clone());
            } else if ids.contains(&lane) {
                echo.push(app.clone());
            }
        }
        (main, echo)
    }

    /// Devices an output may pick: its own, and any no other output uses.
    pub fn free_devices(&self, lane: u32) -> Vec<&Device> {
        self.devices
            .iter()
            .filter(|d| !self.lanes.iter().any(|l| l.id != lane && l.device.as_deref() == Some(&d.id)))
            .collect()
    }

    pub fn set_lane_device(&mut self, lane: u32, device: &str) {
        let Some(i) = self.lane_index(lane) else { return };
        if self.lanes[i].device.as_deref() == Some(device) {
            return;
        }
        self.lanes[i].device = Some(device.to_owned());
        if self.lanes[i].dsp_active() {
            // The output's processing now plays on the new device.
            self.send_dsp();
        }
        self.retarget(lane);
        self.save();
    }

    /// One equalizer band, dB. `done` is false while the slider is still moving.
    pub fn set_lane_eq(&mut self, lane: u32, band: usize, db: f32, done: bool) {
        if band >= dsp::BANDS.len() {
            return;
        }
        // Half-dB steps.
        let db = (db.clamp(*dsp::GAIN_DB.start(), *dsp::GAIN_DB.end()) * 2.0).round() / 2.0;
        self.change_dsp(lane, |l| l.eq[band] = db, done);
    }

    /// The output's delay, ms.
    pub fn set_lane_delay(&mut self, lane: u32, ms: f32, done: bool) {
        let ms = ms.clamp(*dsp::DELAY_MS.start(), *dsp::DELAY_MS.end()).round();
        self.change_dsp(lane, |l| l.delay_ms = ms, done);
    }

    /// Flat equalizer, no delay.
    pub fn reset_lane_dsp(&mut self, lane: u32) {
        self.change_dsp(
            lane,
            |l| {
                l.eq = [0.0; 5];
                l.delay_ms = 0.0;
            },
            true,
        );
    }

    fn change_dsp(&mut self, lane: u32, f: impl FnOnce(&mut Lane), done: bool) {
        let Some(i) = self.lane_index(lane) else { return };
        let before = self.lanes[i].clone();
        f(&mut self.lanes[i]);
        if self.lanes[i] == before {
            return;
        }
        self.send_dsp();
        if before.dsp_active() != self.lanes[i].dsp_active() {
            // Turned on or off: the output's apps and echoes go through it, or around it.
            self.retarget(lane);
        }
        if done {
            self.save();
        }
    }

    pub fn toggle_tuning(&mut self, lane: u32) {
        self.tuning = if self.tuning == Some(lane) { None } else { Some(lane) };
    }

    /// `done` is false while the slider is still being dragged.
    pub fn set_lane_volume(&mut self, lane: u32, volume: f32, done: bool) {
        let Some(i) = self.lane_index(lane) else { return };
        let volume = volume.clamp(0.0, 1.0);
        self.lanes[i].volume = volume;
        let (main, echo) = self.split_by_role(lane);
        for app in main {
            self.send(Cmd::Gain { app, gain: volume });
        }
        for app in echo {
            self.send_mirrors(&app);
        }
        if done {
            self.save();
        }
    }

    /// A fresh view of the system from the audio thread. Re-applies rules to
    /// apps that (re)appeared or drifted off their output's device.
    pub fn apply_snapshot(&mut self, devices: Vec<Device>, apps: Vec<App>) {
        self.devices = devices;
        self.apps = apps;
        self.connected = true;
        let mut cmds = Vec::new();
        let mut seen = HashMap::new();
        for app in &self.apps {
            seen.insert(app.key.clone(), app.streams);
            let Some(lane) = self.main_lane(&app.key).and_then(|id| self.lane(id)) else { continue };
            if let (Some(dev), Some(target)) = (&lane.device, lane.route_target()) {
                let present = self.devices.iter().any(|d| &d.id == dev);
                if present && !app.devices.iter().any(|d| *d == target) {
                    cmds.push(Cmd::Route { app: app.key.clone(), device: Some(target) });
                }
            }
            if self.seen_streams.get(&app.key) != Some(&app.streams) {
                cmds.push(Cmd::Gain { app: app.key.clone(), gain: lane.volume });
                // The audio thread keeps echoes going for new streams, but only once it
                // has heard of them: after a restart, the first sight of the app tells it.
                if self.lanes_of(&app.key).len() > 1 {
                    cmds.push(Cmd::Mirrors { app: app.key.clone(), mirrors: self.mirrors_of(&app.key) });
                }
            }
        }
        self.seen_streams = seen;
        for c in cmds {
            self.send(c);
        }
    }

    // ---- dragging -------------------------------------------------------

    pub fn drag_down(&mut self, app: &str, from: Option<u32>, x: f32, y: f32, grab: (f32, f32), w: f32) {
        self.menu = None;
        self.drag = Some(DragState {
            app: app.to_owned(),
            from,
            x,
            y,
            start: (x, y),
            grab,
            w,
            active: false,
            over: None,
            copy: false,
        });
    }

    /// Returns true once the pointer has moved past the slop (4 pt).
    pub fn drag_move(&mut self, x: f32, y: f32, copy: bool) -> bool {
        let Some(d) = &mut self.drag else { return false };
        if !d.active && (x - d.start.0).hypot(y - d.start.1) >= 4.0 {
            d.active = true;
        }
        d.x = x;
        d.y = y;
        d.copy = copy;
        d.active
    }

    pub fn drag_over(&mut self, over: Option<Target>) {
        if let Some(d) = &mut self.drag {
            d.over = over;
        }
    }

    pub fn drag_up(&mut self, cancelled: bool, copy: bool) {
        let Some(d) = self.drag.take() else { return };
        if cancelled || !d.active {
            return;
        }
        match d.over {
            Some(Target::Lane(id)) => self.place(&d.app, d.from, Some(id), copy),
            Some(Target::Sources) => {
                if let Some(from) = d.from {
                    self.place(&d.app, Some(from), None, false);
                }
            }
            None => {}
        }
    }
}

fn dedup_keep_order(ids: &mut Vec<u32>) {
    let mut seen = Vec::with_capacity(ids.len());
    ids.retain(|id| {
        let new = !seen.contains(id);
        seen.push(*id);
        new
    });
}

/// `%APPDATA%\choral-chambers\settings.json` on Windows, `$XDG_CONFIG_HOME/choral-chambers/settings.json`
/// (or `~/.config/...`) elsewhere.
fn config_path() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    }?;
    Some(base.join("choral-chambers").join("settings.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    fn state() -> State {
        let mut s = State::default();
        demo::fill(&mut s);
        s.outbox.clear();
        s
    }

    fn drag(s: &mut State, app: &str, from: Option<u32>, to: Option<Target>, copy: bool) {
        s.drag_down(app, from, 10.0, 10.0, (4.0, 4.0), 180.0);
        s.drag_move(400.0, 200.0, copy);
        s.drag_over(to);
        s.drag_up(false, copy);
    }

    fn device(s: &State, lane: u32) -> String {
        s.lane(lane).unwrap().device.clone().unwrap()
    }

    #[test]
    fn dropping_on_an_output_routes_and_applies_its_volume() {
        let mut s = state();
        let lane = s.lanes[1].clone();
        drag(&mut s, "firefox", None, Some(Target::Lane(lane.id)), false);
        assert_eq!(s.lanes_of("firefox"), vec![lane.id]);
        assert_eq!(
            s.outbox,
            vec![
                Cmd::Route { app: "firefox".into(), device: lane.device.clone() },
                Cmd::Gain { app: "firefox".into(), gain: lane.volume },
            ]
        );
    }

    #[test]
    fn dropping_on_sources_gives_the_app_back_to_the_default() {
        let mut s = state();
        let lane = s.main_lane("discord").unwrap();
        drag(&mut s, "discord", Some(lane), Some(Target::Sources), false);
        assert!(s.lanes_of("discord").is_empty());
        assert_eq!(
            s.outbox,
            vec![Cmd::Route { app: "discord".into(), device: None }, Cmd::Gain { app: "discord".into(), gain: 1.0 }]
        );
    }

    #[test]
    fn a_press_without_moving_or_a_drop_outside_changes_nothing() {
        let mut s = state();
        s.drag_down("firefox", None, 0.0, 0.0, (0.0, 0.0), 180.0);
        s.drag_up(false, false);
        s.drag_down("firefox", None, 0.0, 0.0, (0.0, 0.0), 180.0);
        s.drag_move(5.0, 900.0, false);
        s.drag_over(None);
        s.drag_up(false, false);
        assert!(s.lanes_of("firefox").is_empty());
        assert!(s.outbox.is_empty());
    }

    #[test]
    fn moving_between_outputs_moves_the_main_output() {
        let mut s = state();
        drag(&mut s, "discord", Some(1), Some(Target::Lane(2)), false);
        assert_eq!(s.lanes_of("discord"), vec![2]);
        assert!(s.outbox.contains(&Cmd::Route { app: "discord".into(), device: Some(device(&s, 2)) }));
    }

    #[test]
    fn ctrl_drop_adds_an_echo_and_keeps_the_main_output() {
        let mut s = state();
        drag(&mut s, "discord", Some(1), Some(Target::Lane(3)), true);
        assert_eq!(s.lanes_of("discord"), vec![1, 3]);
        assert!(s.is_echo("discord", 3));
        let gain = s.lane(3).unwrap().volume;
        assert_eq!(
            s.outbox,
            vec![Cmd::Mirrors {
                app: "discord".into(),
                mirrors: vec![Mirror { device: device(&s, 3), gain }]
            }]
        );
    }

    #[test]
    fn an_echoes_volume_comes_from_its_output() {
        let mut s = state();
        s.place("discord", None, Some(3), true);
        s.outbox.clear();
        s.set_lane_volume(3, 0.25, true);
        assert!(s.outbox.contains(&Cmd::Mirrors {
            app: "discord".into(),
            mirrors: vec![Mirror { device: device(&s, 3), gain: 0.25 }]
        }));
        assert!(!s.outbox.iter().any(|c| matches!(c, Cmd::Gain { app, .. } if app == "discord")));
    }

    #[test]
    fn dropping_an_echo_on_sources_removes_only_the_echo() {
        let mut s = state();
        s.place("discord", None, Some(3), true);
        s.outbox.clear();
        drag(&mut s, "discord", Some(3), Some(Target::Sources), false);
        assert_eq!(s.lanes_of("discord"), vec![1]);
        assert_eq!(s.outbox, vec![Cmd::Mirrors { app: "discord".into(), mirrors: vec![] }]);
    }

    #[test]
    fn taking_out_the_main_output_promotes_the_echo() {
        let mut s = state();
        s.place("discord", None, Some(3), true);
        s.outbox.clear();
        s.place("discord", Some(1), None, false);
        assert_eq!(s.lanes_of("discord"), vec![3]);
        assert!(s.outbox.contains(&Cmd::Route { app: "discord".into(), device: Some(device(&s, 3)) }));
        assert!(s.outbox.contains(&Cmd::Mirrors { app: "discord".into(), mirrors: vec![] }));
    }

    #[test]
    fn the_menu_toggles_outputs() {
        let mut s = state();
        s.toggle("discord", 2);
        assert_eq!(s.lanes_of("discord"), vec![1, 2]);
        s.toggle("discord", 2);
        assert_eq!(s.lanes_of("discord"), vec![1]);
        s.toggle("firefox", 2);
        assert_eq!(s.lanes_of("firefox"), vec![2], "an app in no output gets it as main");
    }

    #[test]
    fn output_volume_reaches_only_its_main_apps_as_gain() {
        let mut s = state();
        let id = s.main_lane("spotify").unwrap();
        s.set_lane_volume(id, 0.3, true);
        assert!(s.outbox.iter().all(|c| matches!(c, Cmd::Gain { gain, .. } if *gain == 0.3)));
        let mut apps: Vec<_> =
            s.outbox.iter().map(|c| if let Cmd::Gain { app, .. } = c { app.clone() } else { unreachable!() }).collect();
        apps.sort();
        let mut want: Vec<_> = s.apps_in(id).map(|a| a.key.clone()).collect();
        want.sort();
        assert_eq!(apps, want);
    }

    #[test]
    fn changing_an_outputs_device_moves_its_apps_and_echoes() {
        let mut s = state();
        s.place("discord", None, Some(3), true);
        s.outbox.clear();
        let free = s.free_devices(3).into_iter().find(|d| s.lane(3).unwrap().device.as_deref() != Some(&d.id));
        let dev = free.expect("a free device").id.clone();
        s.set_lane_device(3, &dev);
        assert!(s.outbox.contains(&Cmd::Route { app: "spotify".into(), device: Some(dev.clone()) }));
        let gain = s.lane(3).unwrap().volume;
        assert!(s.outbox.contains(&Cmd::Mirrors { app: "discord".into(), mirrors: vec![Mirror { device: dev, gain }] }));
    }

    #[test]
    fn two_outputs_never_share_a_device() {
        let s = state();
        for lane in &s.lanes {
            let free = s.free_devices(lane.id);
            for other in s.lanes.iter().filter(|l| l.id != lane.id) {
                assert!(!free.iter().any(|d| other.device.as_deref() == Some(&d.id)));
            }
        }
    }

    #[test]
    fn at_most_four_outputs() {
        let mut s = state();
        for _ in 0..10 {
            s.add_lane();
        }
        assert_eq!(s.lanes.len(), MAX_LANES);
    }

    #[test]
    fn removing_an_output_resets_its_apps() {
        let mut s = state();
        let id = s.main_lane("spotify").unwrap();
        s.remove_lane(id);
        assert!(s.lanes_of("spotify").is_empty());
        assert!(s.outbox.contains(&Cmd::Route { app: "spotify".into(), device: None }));
    }

    #[test]
    fn a_reopened_app_gets_its_rules_again() {
        let mut s = state();
        s.place("spotify", None, Some(1), true);
        s.outbox.clear();
        let dev = device(&s, s.main_lane("spotify").unwrap());
        let devices = s.devices.clone();
        // Spotify restarts: it shows up on the default device with a new stream.
        let mut apps = s.apps.clone();
        let sp = apps.iter_mut().find(|a| a.key == "spotify").unwrap();
        sp.devices = vec!["default-sink".into()];
        sp.streams += 1;
        s.apply_snapshot(devices, apps);
        assert!(s.outbox.contains(&Cmd::Route { app: "spotify".into(), device: Some(dev) }));
        assert!(s.outbox.iter().any(|c| matches!(c, Cmd::Gain { app, .. } if app == "spotify")));
        assert!(s.outbox.iter().any(|c| matches!(c, Cmd::Mirrors { app, mirrors } if app == "spotify" && mirrors.len() == 1)));
    }

    #[test]
    fn saved_state_round_trips() {
        let mut s = state();
        s.place("discord", None, Some(3), true);
        let json = serde_json::to_vec(&s.saved()).unwrap();
        let mut back = State::default();
        back.restore(serde_json::from_slice(&json).unwrap());
        assert_eq!(back.routes, s.routes);
        assert_eq!(back.lanes, s.lanes);
    }

    #[test]
    fn turning_on_an_equalizer_sends_its_output_first_then_reroutes_through_it() {
        let mut s = state();
        s.place("discord", None, Some(1), false); // discord's main is 1 already
        s.place("game", None, Some(1), true); // game echoes in 1
        s.outbox.clear();
        s.set_lane_eq(1, 2, 4.0, true);
        let key = dsp_key(1);
        let dev = device(&s, 1);
        assert_eq!(
            s.outbox[0],
            Cmd::Dsp(vec![DspOutput { key: key.clone(), device: dev, eq_db: [0.0, 0.0, 4.0, 0.0, 0.0], delay_ms: 0.0 }])
        );
        let want_route = if DSP_ON_ROUTES { key.clone() } else { device(&s, 1) };
        assert!(s.outbox.contains(&Cmd::Route { app: "discord".into(), device: Some(want_route) }));
        assert!(s.outbox.iter().any(|c| matches!(c, Cmd::Mirrors { app, mirrors }
            if app == "game" && mirrors[0].device == key)));
    }

    #[test]
    fn moving_a_slider_while_active_only_updates_the_processing() {
        let mut s = state();
        s.set_lane_delay(1, 100.0, true);
        s.outbox.clear();
        s.set_lane_delay(1, 140.4, false);
        assert_eq!(s.outbox.len(), 1);
        assert!(matches!(&s.outbox[0], Cmd::Dsp(o) if o[0].delay_ms == 140.0));
    }

    #[test]
    fn resetting_goes_back_to_the_device() {
        let mut s = state();
        s.set_lane_delay(1, 80.0, true);
        s.set_lane_eq(1, 0, 3.0, true);
        s.outbox.clear();
        s.reset_lane_dsp(1);
        assert_eq!(s.outbox[0], Cmd::Dsp(vec![]));
        assert!(s.outbox.contains(&Cmd::Route { app: "discord".into(), device: Some(device(&s, 1)) }));
        assert!(!s.lane(1).unwrap().dsp_active());
    }

    #[test]
    fn eq_and_delay_are_clamped_and_stepped() {
        let mut s = state();
        s.set_lane_eq(2, 4, 20.0, true);
        s.set_lane_eq(2, 0, -3.26, true);
        s.set_lane_delay(2, 9000.0, true);
        let l = s.lane(2).unwrap();
        assert_eq!(l.eq, [-3.5, 0.0, 0.0, 0.0, 12.0]);
        assert_eq!(l.delay_ms, 500.0);
        s.set_lane_eq(2, 9, 3.0, true); // no such band: ignored
    }

    #[test]
    fn an_active_lane_whose_app_drifted_to_the_bare_device_is_rerouted() {
        let mut s = state();
        s.set_lane_delay(1, 50.0, true);
        s.outbox.clear();
        let devices = s.devices.clone();
        let apps = s.apps.clone(); // discord still reports the bare headphones
        s.apply_snapshot(devices, apps);
        let rerouted = s.outbox.contains(&Cmd::Route { app: "discord".into(), device: Some(dsp_key(1)) });
        assert_eq!(rerouted, DSP_ON_ROUTES);
    }

    #[test]
    fn connecting_sends_the_processing_before_anything_else() {
        let mut s = state();
        s.set_lane_eq(3, 1, 2.0, true);
        s.outbox.clear();
        let (tx, rx) = std::sync::mpsc::channel();
        s.connect(tx);
        assert!(matches!(rx.try_recv(), Ok(Cmd::Dsp(o)) if o.len() == 1 && o[0].key == dsp_key(3)));
    }

    #[test]
    fn settings_without_eq_or_delay_still_load() {
        let old = r#"{"lanes":[{"id":1,"device":"a","volume":1.0}],"routes":{"x":[1]}}"#;
        let mut s = State::default();
        s.restore(serde_json::from_str(old).unwrap());
        assert_eq!(s.lane(1).unwrap().eq, [0.0; 5]);
        assert!(!s.lane(1).unwrap().dsp_active());
    }

    #[test]
    fn settings_from_before_echoes_still_load() {
        let old = r#"{"lanes":[{"id":1,"device":"a","volume":1.0},{"id":2,"device":"b","volume":0.5}],
                      "routes":{"spotify":2,"gone":9}}"#;
        let mut s = State::default();
        s.restore(serde_json::from_str(old).unwrap());
        assert_eq!(s.lanes_of("spotify"), vec![2]);
        assert!(s.lanes_of("gone").is_empty(), "rules for removed outputs are dropped");
    }
}
