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
        Lane::new(1, Some("usb-headphones".into()), 0.8),
        Lane::new(2, Some("hdmi-monitor".into()), 0.55),
        Lane::new(3, Some("spdif-speakers".into()), 1.0),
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
    s.lanes = vec![Lane::new(1, Some("usb-headphones".into()), 1.0)];
    s.connected = true;
}

/// `demo` with the first output's equalizer and delay panel open: its headphones
/// play 120 ms late to line up with a slower Bluetooth echo.
pub fn tuning(s: &mut State) {
    fill(s);
    if let Some(l) = s.lanes.iter_mut().find(|l| l.id == 1) {
        l.eq = [2.0, 0.0, -1.5, 1.0, 3.0];
        l.delay_ms = 120.0;
    }
    s.tuning = Some(1);
}
