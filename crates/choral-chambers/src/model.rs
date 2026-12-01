//! App state and the routing rules. No UI and no audio calls here: changes go
//! out as [`Cmd`]s to the audio worker, so this is testable headless.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::mpsc::Sender,
};

use chambers_audio::{App, Device};
use serde::{Deserialize, Serialize};

pub const MAX_LANES: usize = 4;

/// Work for the audio thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// Send every stream of `app` to `device` (`None`: back to the system default).
    Route { app: String, device: Option<String> },
    /// Per-app gain, 0..=1: how an output's volume reaches the apps inside it.
    Gain { app: String, gain: f32 },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Lane {
    pub id: u32,
    /// Device id (PipeWire `node.name` / Windows endpoint id).
    pub device: Option<String>,
    pub volume: f32,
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
}

/// What survives a restart.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Saved {
    pub lanes: Vec<Lane>,
    /// App key → lane id.
    pub routes: BTreeMap<String, u32>,
}

#[derive(Default)]
pub struct State {
    pub devices: Vec<Device>,
    pub apps: Vec<App>,
    pub lanes: Vec<Lane>,
    pub routes: BTreeMap<String, u32>,
    pub drag: Option<DragState>,
    /// Lane whose device picker is open.
    pub open_picker: Option<u32>,
    /// App whose context menu is open, and where.
    pub menu: Option<(String, rune::PointerPress)>,
    pub status: Option<String>,
    /// False until the first snapshot arrives from the audio thread.
    pub connected: bool,
    /// The serif font is registered (first frame).
    pub fonts_ready: bool,
    /// Stream count per app at the last snapshot, to re-send gain to new streams.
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
        s.lanes = saved.lanes;
        s.lanes.truncate(MAX_LANES);
        s.routes = saved.routes;
        s.routes.retain(|_, l| saved_lane_exists(&s.lanes, *l));
        if s.lanes.is_empty() {
            s.add_lane();
        }
        s
    }

    pub fn connect(&mut self, tx: Sender<Cmd>) {
        self.cmds = Some(tx);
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
        let saved = Saved { lanes: self.lanes.clone(), routes: self.routes.clone() };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(&saved) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn lane(&self, id: u32) -> Option<&Lane> {
        self.lanes.iter().find(|l| l.id == id)
    }

    pub fn lane_index(&self, id: u32) -> Option<usize> {
        self.lanes.iter().position(|l| l.id == id)
    }

    pub fn lane_of(&self, app: &str) -> Option<u32> {
        self.routes.get(app).copied().filter(|id| self.lane(*id).is_some())
    }

    pub fn device(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == id)
    }

    pub fn apps_in(&self, lane: u32) -> impl Iterator<Item = &App> {
        self.apps.iter().filter(move |a| self.lane_of(&a.key) == Some(lane))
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
        self.lanes.push(Lane { id, device, volume: 1.0 });
        self.save();
    }

    /// Remove an output; its apps go back to the system default.
    pub fn remove_lane(&mut self, id: u32) {
        let apps: Vec<String> =
            self.routes.iter().filter(|(_, l)| **l == id).map(|(a, _)| a.clone()).collect();
        for app in apps {
            self.assign(&app, None);
        }
        self.lanes.retain(|l| l.id != id);
        if self.open_picker == Some(id) {
            self.open_picker = None;
        }
        self.save();
    }

    /// Put `app` in an output (`None`: take it out, back to the default device).
    pub fn assign(&mut self, app: &str, lane: Option<u32>) {
        match lane.and_then(|id| self.lane(id).cloned()) {
            Some(l) => {
                if self.lane_of(app) == Some(l.id) {
                    return;
                }
                self.routes.insert(app.to_owned(), l.id);
                if let Some(dev) = l.device {
                    self.send(Cmd::Route { app: app.into(), device: Some(dev) });
                }
                self.send(Cmd::Gain { app: app.into(), gain: l.volume });
            }
            None => {
                if self.routes.remove(app).is_none() {
                    return;
                }
                self.send(Cmd::Route { app: app.into(), device: None });
                self.send(Cmd::Gain { app: app.into(), gain: 1.0 });
            }
        }
        self.save();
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
        let apps: Vec<String> = self.apps_in(lane).map(|a| a.key.clone()).collect();
        for app in apps {
            self.send(Cmd::Route { app, device: Some(device.to_owned()) });
        }
        self.save();
    }

    /// `done` is false while the slider is still being dragged.
    pub fn set_lane_volume(&mut self, lane: u32, volume: f32, done: bool) {
        let Some(i) = self.lane_index(lane) else { return };
        let volume = volume.clamp(0.0, 1.0);
        self.lanes[i].volume = volume;
        let apps: Vec<String> = self.apps_in(lane).map(|a| a.key.clone()).collect();
        for app in apps {
            self.send(Cmd::Gain { app, gain: volume });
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
            let Some(lane) = self.lane_of(&app.key).and_then(|id| self.lane(id)) else { continue };
            if let Some(dev) = &lane.device {
                let present = self.devices.iter().any(|d| &d.id == dev);
                if present && !app.devices.iter().any(|d| d == dev) {
                    cmds.push(Cmd::Route { app: app.key.clone(), device: Some(dev.clone()) });
                }
            }
            if self.seen_streams.get(&app.key) != Some(&app.streams) {
                cmds.push(Cmd::Gain { app: app.key.clone(), gain: lane.volume });
            }
        }
        self.seen_streams = seen;
        for c in cmds {
            self.send(c);
        }
    }

    // ---- dragging -------------------------------------------------------

    pub fn drag_down(&mut self, app: &str, x: f32, y: f32, grab: (f32, f32), w: f32) {
        self.menu = None;
        self.drag =
            Some(DragState { app: app.to_owned(), x, y, start: (x, y), grab, w, active: false, over: None });
    }

    /// Returns true once the pointer has moved past the slop (4 pt).
    pub fn drag_move(&mut self, x: f32, y: f32) -> bool {
        let Some(d) = &mut self.drag else { return false };
        if !d.active && (x - d.start.0).hypot(y - d.start.1) >= 4.0 {
            d.active = true;
        }
        d.x = x;
        d.y = y;
        d.active
    }

    pub fn drag_over(&mut self, over: Option<Target>) {
        if let Some(d) = &mut self.drag {
            d.over = over;
        }
    }

    pub fn drag_up(&mut self, cancelled: bool) {
        let Some(d) = self.drag.take() else { return };
        if cancelled || !d.active {
            return;
        }
        match d.over {
            Some(Target::Lane(id)) => self.assign(&d.app, Some(id)),
            Some(Target::Sources) => self.assign(&d.app, None),
            None => {}
        }
    }
}

fn saved_lane_exists(lanes: &[Lane], id: u32) -> bool {
    lanes.iter().any(|l| l.id == id)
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

    #[test]
    fn dropping_on_an_output_routes_and_applies_its_volume() {
        let mut s = state();
        let lane = s.lanes[1].clone();
        s.drag_down("firefox", 10.0, 10.0, (4.0, 4.0), 180.0);
        s.drag_move(400.0, 200.0);
        s.drag_over(Some(Target::Lane(lane.id)));
        s.drag_up(false);
        assert_eq!(s.lane_of("firefox"), Some(lane.id));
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
        assert!(s.lane_of("spotify").is_some());
        s.drag_down("spotify", 0.0, 0.0, (0.0, 0.0), 180.0);
        s.drag_move(50.0, 50.0);
        s.drag_over(Some(Target::Sources));
        s.drag_up(false);
        assert_eq!(s.lane_of("spotify"), None);
        assert_eq!(
            s.outbox,
            vec![Cmd::Route { app: "spotify".into(), device: None }, Cmd::Gain { app: "spotify".into(), gain: 1.0 }]
        );
    }

    #[test]
    fn a_press_without_moving_or_a_drop_outside_changes_nothing() {
        let mut s = state();
        s.drag_down("firefox", 0.0, 0.0, (0.0, 0.0), 180.0);
        s.drag_up(false);
        s.drag_down("firefox", 0.0, 0.0, (0.0, 0.0), 180.0);
        s.drag_move(5.0, 900.0);
        s.drag_over(None);
        s.drag_up(false);
        assert_eq!(s.lane_of("firefox"), None);
        assert!(s.outbox.is_empty());
    }

    #[test]
    fn output_volume_reaches_only_its_apps() {
        let mut s = state();
        let id = s.lane_of("spotify").unwrap();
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
    fn changing_an_outputs_device_moves_its_apps() {
        let mut s = state();
        let id = s.lane_of("spotify").unwrap();
        let free = s.free_devices(id).into_iter().find(|d| s.lane(id).unwrap().device.as_deref() != Some(&d.id));
        let dev = free.expect("a free device").id.clone();
        s.set_lane_device(id, &dev);
        assert!(s.outbox.contains(&Cmd::Route { app: "spotify".into(), device: Some(dev) }));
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
        let id = s.lane_of("spotify").unwrap();
        s.remove_lane(id);
        assert_eq!(s.lane_of("spotify"), None);
        assert!(s.outbox.contains(&Cmd::Route { app: "spotify".into(), device: None }));
    }

    #[test]
    fn a_reopened_app_gets_its_rule_again() {
        let mut s = state();
        let id = s.lane_of("spotify").unwrap();
        let dev = s.lane(id).unwrap().device.clone().unwrap();
        let devices = s.devices.clone();
        // Spotify restarts: it shows up on the default device with a new stream.
        let mut apps = s.apps.clone();
        let sp = apps.iter_mut().find(|a| a.key == "spotify").unwrap();
        sp.devices = vec!["default-sink".into()];
        sp.streams += 1;
        s.apply_snapshot(devices, apps);
        assert!(s.outbox.contains(&Cmd::Route { app: "spotify".into(), device: Some(dev) }));
        assert!(s.outbox.iter().any(|c| matches!(c, Cmd::Gain { app, .. } if app == "spotify")));
    }

    #[test]
    fn saved_state_round_trips() {
        let s = state();
        let saved = Saved { lanes: s.lanes.clone(), routes: s.routes.clone() };
        let back: Saved = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(back, saved);
    }
}
