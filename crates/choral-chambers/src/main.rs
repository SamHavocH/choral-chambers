//! Choral Chambers: drag each app's audio to one of up to four outputs.
//!
//! `cargo run -p choral-chambers` opens the window on the real system audio.
//! `-- --snap out.png --scene demo` renders made-up data headless.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod demo;
mod model;
mod theme;
mod view;
mod worker;

use model::State;
use rune::AppSpec;

/// Rune's headless tooling flags: these runs use scene data, not the real audio.
const HEADLESS_FLAGS: &[&str] = &["--snap", "--tree", "--script", "--list-scenes", "--trace", "--video", "--strip"];

fn spec() -> AppSpec<State> {
    AppSpec {
        min_size: Some((720.0, 420.0)),
        scenes: &[
            ("demo", demo::fill),
            ("dragging", demo::dragging),
            ("echoing", demo::echoing),
            ("tuning", demo::tuning),
            ("empty", demo::empty),
        ],
        poll: Some(poll),
        ..AppSpec::new("Choral Chambers", (1080.0, 600.0), State::load, view::view)
    }
}

/// Registers the serif on the first frame. Adding it through `AppSpec::fonts` would replace
/// Rune's bundled Inter, which the rest of the UI uses.
fn poll(s: &mut State, _clock: f64, tx: &mut rune::Tx) -> bool {
    if s.fonts_ready {
        return false;
    }
    s.fonts_ready = true;
    !tx.add_font(theme::SERIF_FONT).is_empty()
}

fn main() {
    let headless = std::env::args().any(|a| HEADLESS_FLAGS.contains(&a.as_str()));
    // Matches packaging/<id>.desktop, so docks and taskbars show the app's icon on its window.
    rune::set_app_id("io.github.samhavoch.ChoralChambers");
    set_window_icon();
    let app = rune::App::new(spec());
    if !headless {
        let handle = app.handle();
        let tx = worker::spawn(handle.clone());
        handle.update(move |s, _| s.connect(tx));
    }
    app.run();
}

/// The icon on the window's title bar, taskbar button and Alt+Tab entry.
fn set_window_icon() {
    // The exe's own icon resource (build.rs embeds packaging/choral-chambers.ico as id 1).
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    // Linux finds the icon through the desktop entry when one is installed; this covers an
    // AppImage run without desktop integration (KWin and other compositors with
    // xdg-toplevel-icon, and X11).
    #[cfg(not(windows))]
    if let Err(e) = rune::set_app_icon(include_bytes!("../assets/icon-256.png").as_slice()) {
        eprintln!("window icon: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{App, Env, Pick};

    fn runtime(scene: fn(&mut State)) -> rune::Runtime<State> {
        let mut rt = App::new(spec()).headless_runtime((1080.0, 600.0), Env::new(true, 1.0));
        rt.update(|s, _| {
            *s = State::default();
            scene(s);
            s.outbox.clear();
        });
        rt.frame(0.0);
        rt.frame(0.0);
        rt
    }

    fn center(rt: &rune::Runtime<State>, key: &str) -> (f32, f32) {
        rt.find(key).unwrap_or_else(|| panic!("no element {key:?}"))
    }

    #[test]
    fn dragging_a_chip_onto_an_output_routes_the_app() {
        let mut rt = runtime(demo::fill);
        let (x, y) = center(&rt, "app-firefox");
        let (tx, ty) = center(&rt, "lane-2");
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        for i in 1..=12 {
            let f = i as f32 / 12.0;
            rt.pointer_move(x + (tx - x) * f, y + (ty - y) * f);
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.state.drag.as_ref().is_some_and(|d| d.active), "the drag is live");
        assert_eq!(rt.state.drag.as_ref().unwrap().over, Some(model::Target::Lane(2)));
        assert!(rt.element_at_with(tx, ty, Pick::new()).is_some());
        rt.pointer_up(tx, ty);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.lanes_of("firefox"), vec![2]);
        assert!(rt.state.drag.is_none());
        assert!(rt.find("app-firefox-in-2").is_some(), "the chip now sits in the output");
        assert!(rt.find("app-firefox").is_none(), "and left Sources");
    }

    #[test]
    fn the_add_button_stops_at_four_outputs() {
        let mut rt = runtime(demo::fill);
        assert_eq!(rt.state.lanes.len(), 3);
        let (x, y) = center(&rt, "add-lane");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        rt.frame(0.0);
        assert_eq!(rt.state.lanes.len(), 4);
        assert!(rt.find("add-lane").is_none(), "no add button at the limit");
    }

    fn click(rt: &mut rune::Runtime<State>, key: &str) {
        let (x, y) = center(rt, key);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        rt.frame(0.0);
    }

    #[test]
    fn the_tuning_row_opens_the_equalizer_and_reset_clears_it() {
        let mut rt = runtime(demo::fill);
        assert!(rt.find("tuning-1").is_none());
        click(&mut rt, "tune-1");
        assert_eq!(rt.state.tuning, Some(1));
        for i in 0..5 {
            assert!(rt.find(&format!("eq-1-{i}")).is_some(), "band {i} slider");
        }
        assert!(rt.find("delay-1").is_some());

        rt.update(|s, _| {
            s.set_lane_eq(1, 2, 4.0, true);
            s.set_lane_delay(1, 120.0, true);
        });
        rt.frame(0.0);
        let shown = |rt: &rune::Runtime<State>, key: &str| {
            rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.text)
        };
        assert_eq!(shown(&rt, "eq-text-1-2").as_deref(), Some("+4 dB"));
        assert_eq!(shown(&rt, "delay-text-1").as_deref(), Some("120 ms"));

        click(&mut rt, "tune-reset-1");
        assert!(!rt.state.lane(1).unwrap().dsp_active());
        click(&mut rt, "tune-1");
        assert_eq!(rt.state.tuning, None);
    }
}
