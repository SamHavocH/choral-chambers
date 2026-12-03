//! `chambers` — spike CLI to validate per-app output routing before the UI.

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use chambers_audio::{App, AudioBackend, Device, DspOutput, Mirror};

#[derive(Parser)]
#[command(name = "chambers", about = "Route each app's audio to an output device")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// List output devices and playing apps (default).
    List,
    /// Send an app to an output device. Both accept a list index or part of the name.
    Route { app: String, device: String },
    /// Give an app back to the system default output.
    Reset { app: String },
    /// Set an app's gain, 0–100 (what an output lane's volume slider will drive).
    Gain { app: String, percent: f32 },
    /// Also play an app on another device (its own output stays), while this runs.
    Mirror {
        app: String,
        device: String,
        /// The copy's volume, 0–100.
        #[arg(long, default_value_t = 100.0)]
        percent: f32,
        /// Stop after this many seconds (0: until Ctrl+C).
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
    /// Play an app through an equalizer and delay on a device, while this runs.
    Dsp {
        app: String,
        device: String,
        /// Five band gains in dB (80 Hz, 250 Hz, 1 kHz, 4 kHz, 10 kHz), comma separated.
        #[arg(long, value_delimiter = ',', default_value = "0,0,0,0,0")]
        eq: Vec<f32>,
        /// Delay in milliseconds.
        #[arg(long, default_value_t = 0.0)]
        delay: f32,
        /// Stop after this many seconds (0: until Ctrl+C).
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut audio = chambers_audio::open()?;
    match cli.cmd.unwrap_or(Cmd::List) {
        Cmd::List => list(audio.as_mut()),
        Cmd::Route { app, device } => {
            let app = find_app(audio.as_mut(), &app)?;
            let dev = find_device(audio.as_mut(), &device)?;
            audio.route(&app.key, Some(&dev.id))?;
            println!("{} → {}", app.name, dev.name);
            Ok(())
        }
        Cmd::Reset { app } => {
            let app = find_app(audio.as_mut(), &app)?;
            audio.route(&app.key, None)?;
            println!("{} → padrão do sistema", app.name);
            Ok(())
        }
        Cmd::Mirror { app, device, percent, seconds } => {
            let app = find_app(audio.as_mut(), &app)?;
            let dev = find_device(audio.as_mut(), &device)?;
            audio.set_mirrors(&app.key, &[Mirror { device: dev.id.clone(), gain: percent / 100.0 }])?;
            println!("{} também → {} ({percent:.0}%)", app.name, dev.name);
            let until = (seconds > 0).then(|| std::time::Instant::now() + std::time::Duration::from_secs(seconds));
            let mut last = std::time::Instant::now();
            while until.is_none_or(|t| std::time::Instant::now() < t) {
                audio.pump(std::time::Duration::from_millis(50));
                if last.elapsed() >= std::time::Duration::from_secs(1) {
                    audio.apps()?; // keeps the copy in step with the app's streams
                    last = std::time::Instant::now();
                }
                for w in audio.take_warnings() {
                    eprintln!("{w}");
                }
            }
            Ok(())
        }
        Cmd::Dsp { app, device, eq, delay, seconds } => {
            let eq: [f32; 5] =
                eq.try_into().map_err(|v: Vec<f32>| anyhow::anyhow!("--eq takes 5 gains, got {}", v.len()))?;
            let app = find_app(audio.as_mut(), &app)?;
            let dev = find_device(audio.as_mut(), &device)?;
            let key = "choral-chambers.cli".to_owned();
            audio.set_dsp(&[DspOutput { key: key.clone(), device: dev.id.clone(), eq_db: eq, delay_ms: delay }])?;
            audio.route(&app.key, Some(&key))?;
            println!("{} → {} com EQ {eq:?} dB, atraso {delay} ms", app.name, dev.name);
            if !audio.dsp_on_routes() {
                eprintln!("aviso: neste sistema o EQ e o atraso só valem para ecos; o app vai direto ao dispositivo");
            }
            let until = (seconds > 0).then(|| std::time::Instant::now() + std::time::Duration::from_secs(seconds));
            while until.is_none_or(|t| std::time::Instant::now() < t) {
                audio.pump(std::time::Duration::from_millis(50));
                for w in audio.take_warnings() {
                    eprintln!("{w}");
                }
            }
            audio.route(&app.key, None)?;
            Ok(())
        }
        Cmd::Gain { app, percent } => {
            let app = find_app(audio.as_mut(), &app)?;
            audio.set_gain(&app.key, percent / 100.0)?;
            println!("{}: {percent:.0}%", app.name);
            Ok(())
        }
    }
}

fn list(audio: &mut dyn AudioBackend) -> Result<()> {
    let devices = audio.devices()?;
    println!("Saídas:");
    for (i, d) in devices.iter().enumerate() {
        let mark = if d.is_default { " (padrão)" } else { "" };
        println!("  [{i}] {}{mark}\n      {}", d.name, d.id);
    }
    println!("\nFontes:");
    let apps = audio.apps()?;
    if apps.is_empty() {
        println!("  (nenhum app tocando)");
    }
    for (i, a) in apps.iter().enumerate() {
        let on: Vec<&str> = a
            .devices
            .iter()
            .map(|id| devices.iter().find(|d| &d.id == id).map_or(id.as_str(), |d| d.name.as_str()))
            .collect();
        let on = if on.is_empty() { "—".to_owned() } else { on.join(", ") };
        println!("  [{i}] {} ({}, {} fluxo(s)) → {on}", a.name, a.key, a.streams);
    }
    Ok(())
}

fn pick<'a, T>(items: &'a [T], query: &str, what: &str, label: impl Fn(&T) -> [&str; 2]) -> Result<&'a T> {
    if let Ok(i) = query.parse::<usize>() {
        return items.get(i).ok_or_else(|| anyhow::anyhow!("no {what} with index {i}"));
    }
    let q = query.to_lowercase();
    let hits: Vec<&T> = items
        .iter()
        .filter(|t| label(t).iter().any(|s| s.to_lowercase().contains(&q)))
        .collect();
    match hits.as_slice() {
        [one] => Ok(one),
        [] => bail!("no {what} matches {query:?} (see `chambers list`)"),
        many => bail!(
            "{query:?} matches {} {what}s: {} — be more specific or use the index",
            many.len(),
            many.iter().map(|t| label(t)[0]).collect::<Vec<_>>().join(", ")
        ),
    }
}

fn find_app(audio: &mut dyn AudioBackend, q: &str) -> Result<App> {
    let apps = audio.apps()?;
    // An exact key wins over substring matches.
    if let Some(a) = apps.iter().find(|a| a.key == q) {
        return Ok(a.clone());
    }
    Ok(pick(&apps, q, "app", |a| [a.name.as_str(), a.key.as_str()])?.clone())
}

fn find_device(audio: &mut dyn AudioBackend, q: &str) -> Result<Device> {
    let devs = audio.devices()?;
    if let Some(d) = devs.iter().find(|d| d.id == q) {
        return Ok(d.clone());
    }
    Ok(pick(&devs, q, "device", |d| [d.name.as_str(), d.id.as_str()])?.clone())
}
