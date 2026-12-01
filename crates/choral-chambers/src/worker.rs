//! The audio thread: owns the platform backend (PipeWire objects and COM
//! interfaces stay on the thread that made them), runs commands from the UI and
//! sends it a fresh snapshot after each batch and once a second.

use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Duration,
};

use rune::AppHandle;

use crate::model::{Cmd, State};

const REFRESH: Duration = Duration::from_secs(1);

pub fn spawn(handle: AppHandle<State>) -> Sender<Cmd> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("chambers-audio".into())
        .spawn(move || run(rx, handle))
        .expect("spawning the audio thread");
    tx
}

fn run(rx: Receiver<Cmd>, ui: AppHandle<State>) {
    let mut audio = match chambers_audio::open() {
        Ok(a) => a,
        Err(e) => {
            let msg = format!("Sem acesso ao áudio: {e:#}");
            ui.update(move |s, _| s.status = Some(msg));
            return;
        }
    };
    loop {
        let mut batch = Vec::new();
        match rx.recv_timeout(REFRESH) {
            Ok(c) => batch.push(c),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        batch.extend(rx.try_iter());

        let mut errors = Vec::new();
        for cmd in coalesce(batch) {
            let r = match &cmd {
                Cmd::Route { app, device } => audio.route(app, device.as_deref()),
                Cmd::Gain { app, gain } => audio.set_gain(app, *gain),
            };
            // An app that stopped between snapshot and command is not an error worth showing.
            if let Err(e) = r {
                let e = format!("{e:#}");
                if !e.starts_with("no playing app") {
                    errors.push(e);
                }
            }
        }

        let snapshot = audio.devices().and_then(|d| Ok((d, audio.apps()?)));
        ui.update(move |s, _| {
            match snapshot {
                Ok((devices, apps)) => s.apply_snapshot(devices, apps),
                Err(e) => errors.push(format!("{e:#}")),
            }
            if let Some(e) = errors.pop() {
                s.status = Some(e);
            }
        });
    }
}

/// Slider drags send a gain per frame: keep only each app's last one, in order.
fn coalesce(batch: Vec<Cmd>) -> Vec<Cmd> {
    let mut out: Vec<Cmd> = Vec::with_capacity(batch.len());
    for cmd in batch {
        if let Cmd::Gain { app, .. } = &cmd {
            out.retain(|c| !matches!(c, Cmd::Gain { app: a, .. } if a == app));
        }
        out.push(cmd);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesce_keeps_the_last_gain_per_app_and_every_route() {
        let g = |a: &str, v: f32| Cmd::Gain { app: a.into(), gain: v };
        let r = |a: &str| Cmd::Route { app: a.into(), device: None };
        let out = coalesce(vec![g("a", 0.1), r("a"), g("b", 0.2), g("a", 0.3), g("a", 0.4)]);
        assert_eq!(out, vec![r("a"), g("b", 0.2), g("a", 0.4)]);
    }
}
