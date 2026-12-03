//! The audio thread: owns the platform backend (PipeWire objects and COM
//! interfaces stay on the thread that made them), runs commands from the UI and
//! sends it a fresh snapshot after each batch and once a second. Between
//! commands it lets the backend work (PipeWire's loop runs the echoes).

use std::{
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use rune::AppHandle;

use crate::model::{Cmd, State};

const REFRESH: Duration = Duration::from_secs(1);
/// How long the backend may work before commands are checked again.
const TICK: Duration = Duration::from_millis(30);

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
    let mut last = Instant::now() - REFRESH;
    loop {
        audio.pump(TICK);
        let mut batch = Vec::new();
        loop {
            match rx.try_recv() {
                Ok(c) => batch.push(c),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if batch.is_empty() && last.elapsed() < REFRESH {
            continue;
        }

        let mut errors = Vec::new();
        for cmd in coalesce(batch) {
            let r = match &cmd {
                Cmd::Route { app, device } => audio.route(app, device.as_deref()),
                Cmd::Gain { app, gain } => audio.set_gain(app, *gain),
                Cmd::Mirrors { app, mirrors } => audio.set_mirrors(app, mirrors),
                Cmd::Dsp(outputs) => audio.set_dsp(outputs),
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
        errors.extend(audio.take_warnings());
        last = Instant::now();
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

/// Slider drags send a gain (or an app's echoes, or the outputs' processing) per
/// frame: keep only the last of each, in order. The processing goes first, so the
/// routes and echoes that name it find it there.
fn coalesce(batch: Vec<Cmd>) -> Vec<Cmd> {
    let mut out: Vec<Cmd> = Vec::with_capacity(batch.len());
    for cmd in batch {
        match &cmd {
            Cmd::Gain { app, .. } => out.retain(|c| !matches!(c, Cmd::Gain { app: a, .. } if a == app)),
            Cmd::Mirrors { app, .. } => out.retain(|c| !matches!(c, Cmd::Mirrors { app: a, .. } if a == app)),
            Cmd::Dsp(_) => out.retain(|c| !matches!(c, Cmd::Dsp(_))),
            Cmd::Route { .. } => {}
        }
        out.push(cmd);
    }
    // Stable: everything else keeps its order.
    out.sort_by_key(|c| !matches!(c, Cmd::Dsp(_)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chambers_audio::Mirror;

    #[test]
    fn coalesce_keeps_the_last_gain_and_echoes_per_app_and_every_route() {
        let g = |a: &str, v: f32| Cmd::Gain { app: a.into(), gain: v };
        let r = |a: &str| Cmd::Route { app: a.into(), device: None };
        let m = |a: &str, v: f32| Cmd::Mirrors { app: a.into(), mirrors: vec![Mirror { device: "d".into(), gain: v }] };
        let out = coalesce(vec![g("a", 0.1), m("a", 0.1), r("a"), g("b", 0.2), g("a", 0.3), m("a", 0.5), g("a", 0.4)]);
        assert_eq!(out, vec![r("a"), g("b", 0.2), m("a", 0.5), g("a", 0.4)]);
    }

    #[test]
    fn coalesce_runs_only_the_last_processing_and_runs_it_first() {
        let r = |a: &str| Cmd::Route { app: a.into(), device: None };
        let d = |ms: f32| {
            Cmd::Dsp(vec![chambers_audio::DspOutput {
                key: "k".into(),
                device: "d".into(),
                eq_db: [0.0; 5],
                delay_ms: ms,
            }])
        };
        assert_eq!(coalesce(vec![d(1.0), r("a"), d(2.0), r("b")]), vec![d(2.0), r("a"), r("b")]);
    }
}
