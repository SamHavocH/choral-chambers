//! Made-up devices and apps for headless scenes (`--snap --scene demo`) and tests.

use chambers_audio::{App, Device};

use crate::model::{Lane, State, Target};

fn dev(id: &str, name: &str, default: bool) -> Device {
    Device { id: id.into(), name: name.into(), is_default: default }
}

fn app(key: &str, name: &str, streams: usize, device: &str) -> App {
    App { key: key.into(), name: name.into(), streams, devices: vec![device.into()] }
}

pub fn fill(s: &mut State) {
    s.devices = vec![
        dev("usb-headphones", "Fone USB", true),
        dev("hdmi-monitor", "Monitor (HDMI)", false),
        dev("spdif-speakers", "Caixas (S/PDIF)", false),
        dev("bt-headset", "Headset Bluetooth", false),
    ];
    s.lanes = vec![
        Lane { id: 1, device: Some("usb-headphones".into()), volume: 0.8 },
        Lane { id: 2, device: Some("hdmi-monitor".into()), volume: 0.55 },
        Lane { id: 3, device: Some("spdif-speakers".into()), volume: 1.0 },
    ];
    s.apps = vec![
        app("discord", "Discord", 1, "usb-headphones"),
        app("firefox", "Firefox", 3, "usb-headphones"),
        app("obs", "OBS Studio", 1, "usb-headphones"),
        app("spotify", "Spotify", 1, "spdif-speakers"),
        app("game", "Jogo", 2, "hdmi-monitor"),
    ];
    // The game plays on the monitor and, as an echo, on the headphones too.
    s.routes = [("discord", vec![1]), ("game", vec![2, 1]), ("spotify", vec![3])]
        .into_iter()
        .map(|(a, l)| (a.to_owned(), l))
        .collect();
    s.apply_snapshot(s.devices.clone(), s.apps.clone());
}

/// `demo` plus Firefox mid-drag over the second output.
pub fn dragging(s: &mut State) {
    fill(s);
    s.drag_down("firefox", None, 60.0, 140.0, (40.0, 18.0), 200.0);
    s.drag_move(520.0, 300.0, false);
    s.drag_over(Some(Target::Lane(2)));
}

/// `demo` plus Spotify Ctrl-dragged from its output onto the first: it will echo there.
pub fn echoing(s: &mut State) {
    fill(s);
    s.drag_down("spotify", Some(3), 820.0, 228.0, (40.0, 18.0), 200.0);
    s.drag_move(330.0, 300.0, true);
    s.drag_over(Some(Target::Lane(1)));
}

pub fn empty(s: &mut State) {
    *s = State::default();
    s.devices = vec![dev("usb-headphones", "Fone USB", true)];
    s.lanes = vec![Lane { id: 1, device: Some("usb-headphones".into()), volume: 1.0 }];
    s.connected = true;
}
