//! The window: sources on the left, up to four outputs to the right.
//! Apps are chips you drag between them; right-click a chip for the same
//! moves from a menu (keyboard and screen-reader friendly).

use std::f32::consts::FRAC_PI_2;

use chambers_audio::App;
use rune::{Cx, Drag, El, Phase, PointerPress, Tx, col, el, row, text, tok};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, MenuItem, Select, Slider, context_menu,
};

use crate::{
    model::{DSP_ON_ROUTES, Lane, MAX_LANES, State, Target},
    theme::{Look, look, roman},
};

const CHIP_H: f32 = 36.0;
const SOURCES_W: f32 = 220.0;
const LANE_MIN_W: f32 = 180.0;
/// Panels are arched at the top, like the hall's windows, and square-ish below.
const ARCH: [f32; 4] = [26.0, 26.0, 6.0, 6.0];

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let l = look();
    let mut layer = Vec::new();

    let mut board = row().key("board").w_full().grow(1.0).gap(12.0).child(sources(s, cx, &l, &mut layer));
    for (i, lane) in s.lanes.iter().enumerate() {
        board = board.child(lane_view(s, cx, &l, &mut layer, lane.id, i + 1));
    }
    if s.can_add_lane() {
        board = board.child(add_lane(&l));
    }

    let footer = row()
        .w_full()
        .justify_between()
        .child(
            text(match (&s.status, s.connected) {
                (Some(msg), _) => msg.clone(),
                (None, false) => "Conectando ao áudio do sistema…".into(),
                (None, true) => {
                    "Ctrl + arrastar toca o app em mais de uma saída · clique direito para mais opções".into()
                }
            })
            .key("status")
            .font(l.k.ty.small)
            .color(if s.status.is_some() { l.candle } else { l.k.c.text_faint }),
        )
        .child(
            text(format!("{} de {MAX_LANES} saídas", s.lanes.len()))
                .key("lane-count")
                .font(l.k.ty.small)
                .color(l.k.c.text_faint),
        );

    if let Some(g) = s.drag.as_ref().filter(|g| g.active) {
        if let Some(app) = s.apps.iter().find(|a| a.key == g.app) {
            let echo = g.copy && g.over.is_some_and(|t| t != Target::Sources);
            let ghost = chip_body(&l, app, "ghost".into(), echo)
                .w(g.w)
                .absolute(g.x - g.grab.0, g.y - g.grab.1)
                .fill(l.panel_hi)
                .border(1.0, l.gold.alpha(0.6))
                .shadow(12.0, 30.0, l.candle.alpha(0.18))
                .inert();
            layer.push(ghost);
        }
    }

    let content = col()
        .w_full()
        .h_full()
        .padding(18.0)
        .gap(16.0)
        .child(header(&l))
        .child(board)
        .child(footer);

    let hall = el()
        .key("hall")
        .w_full()
        .h_full()
        .gradient(l.hall_top, l.hall_bottom)
        .child(candle_glow(&l))
        .child(content);
    rune_kit::root(hall, layer)
}

/// One warm light from above, blurred into the stone.
fn candle_glow(l: &Look) -> El {
    row()
        .absolute(0.0, -190.0)
        .w_full()
        .justify_center()
        .inert()
        .child(el().size(620.0, 320.0).radius(310.0).fill(l.candle.alpha(0.13)).blur(90.0))
}

/// A brass hairline that fades out at its far end.
fn hairline(l: &Look, toward_center: bool) -> El {
    let (a, b) = (l.gold.alpha(0.0), l.gold.alpha(0.55));
    let stops = if toward_center { [(0.0, a), (1.0, b)] } else { [(0.0, b), (1.0, a)] };
    el().w(120.0).h(1.0).linear_gradient(FRAC_PI_2, stops)
}

fn lozenge(l: &Look, size: f32) -> El {
    // A small rotated square drawn as a diamond: a rounded box at 45° reads too soft,
    // so use a glyph.
    text("◆").font(rune::TextStyle::new(size, 400.0)).color(l.gold.alpha(0.8))
}

fn header(l: &Look) -> El {
    col()
        .w_full()
        .items_center()
        .gap(4.0)
        .child(
            row()
                .items_center()
                .gap(14.0)
                .child(hairline(l, true))
                .child(lozenge(l, 8.0))
                .child(text("Choral Chambers").key("title").font(l.title()).color(l.parchment))
                .child(lozenge(l, 8.0))
                .child(hairline(l, false)),
        )
        .child(
            text("Arraste cada app para a saída onde ele deve soar")
                .font(l.k.ty.small)
                .color(l.k.c.text_muted),
        )
}

fn panel(l: &Look, highlight: bool) -> El {
    col()
        .h_full()
        .padding(14.0)
        .gap(8.0)
        .corners(ARCH)
        .fill(if highlight { l.panel_hi } else { l.panel })
        .border(1.0, if highlight { l.gold.alpha(0.75) } else { l.brass })
        .shadow(if highlight { 0.0 } else { 6.0 }, if highlight { 26.0 } else { 18.0 }, if highlight {
            l.candle.alpha(0.22)
        } else {
            rune::Color::BLACK.alpha(0.35)
        })
        .motion(tok::motion::SNAPPY)
}

fn panel_title(l: &Look, label: String) -> El {
    text(label).font(l.heading()).color(l.parchment)
}

fn over(s: &State, t: Target) -> bool {
    s.drag.as_ref().is_some_and(|g| g.active && g.over == Some(t))
}

fn sources(s: &State, cx: &mut Cx<State>, l: &Look, layer: &mut Vec<El>) -> El {
    let free: Vec<&App> = s.apps.iter().filter(|a| s.lanes_of(&a.key).is_empty()).collect();
    let mut p = panel(l, over(s, Target::Sources))
        .key("sources")
        .data(Target::Sources)
        .w(SOURCES_W)
        .label("Fontes sem saída")
        .child(row().w_full().justify_center().padding(2.0).child(panel_title(l, "Fontes".into())))
        .child(el().h(6.0));
    if free.is_empty() {
        let hint = if s.apps.is_empty() { "Nenhum app tocando áudio" } else { "Todos os apps têm uma saída" };
        p = p.child(empty_hint(l, hint));
    }
    for app in free {
        p = p.child(chip(s, cx, l, layer, app, None));
    }
    p
}

fn lane_view(s: &State, cx: &mut Cx<State>, l: &Look, layer: &mut Vec<El>, id: u32, n: usize) -> El {
    let k = &l.k;
    let lane = s.lane(id).expect("lane exists");

    let names: Vec<String> = s.free_devices(id).iter().map(|d| d.name.clone()).collect();
    let current = lane.device.as_deref().and_then(|d| s.device(d)).map(|d| d.name.clone());
    let missing = lane.device.is_some() && current.is_none();
    let picker = Select::new(format!("device-{id}"), &names)
        .current(current.as_deref())
        .placeholder(if missing { "Dispositivo desconectado" } else { "Escolha um dispositivo" })
        .invalid(missing)
        .fill()
        .open(s.open_picker == Some(id))
        .on_toggle(move |s: &mut State| s.open_picker = if s.open_picker == Some(id) { None } else { Some(id) })
        .on_close(|s: &mut State| s.open_picker = None)
        .on_choose(move |s: &mut State, name: &str, _: &mut Tx| {
            s.open_picker = None;
            if let Some(dev) = s.devices.iter().find(|d| d.name == name).map(|d| d.id.clone()) {
                s.set_lane_device(id, &dev);
            }
        })
        .build(k, layer);

    // The slider takes a fixed width: fit it to the lane as laid out (padding 14 × 2,
    // then the percentage and its gap).
    let lane_w = cx.layout(&format!("lane-{id}")).map_or(LANE_MIN_W, |r| r[2]);
    let pct = format!("{:.0}%", lane.volume * 100.0);
    let slider = Slider::new(format!("volume-{id}"), lane.volume)
        .range(0.0..=1.0)
        .label(format!("Volume da saída {n}"))
        .hide_label()
        .value_text(pct.clone())
        .width((lane_w - 28.0 - 46.0).max(80.0))
        .on_change(move |s: &mut State, v: f32, done: bool| s.set_lane_volume(id, v, done))
        .build(k);
    let volume = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(slider)
        .child(text(pct).key(format!("volume-text-{id}")).font(k.ty.small).color(k.c.text_muted).w(38.0));

    let title = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(el().w(24.0))
        .child(panel_title(l, format!("Saída {}", roman(n))))
        .child(
            IconButton::new(k.glyph.close)
                .variant(IconButtonVariant::Ghost)
                .label(format!("Remover saída {n}"))
                .on_press(move |s: &mut State| s.remove_lane(id))
                .build(k)
                .key(format!("remove-{id}")),
        );

    let mut p = panel(l, over(s, Target::Lane(id)))
        .key(format!("lane-{id}"))
        .data(Target::Lane(id))
        .grow(1.0)
        .min_w(LANE_MIN_W)
        .label(format!("Saída {n}"))
        .child(title)
        .child(picker)
        .child(volume)
        .child(tuning_toggle(s, l, lane, n));
    if s.tuning == Some(id) {
        p = p.child(tuning_panel(l, lane, n, lane_w));
    }
    p = p.child(el().h(4.0));
    let mut any = false;
    for app in s.apps_in(id) {
        any = true;
        p = p.child(chip(s, cx, l, layer, app, Some(id)));
    }
    if !any {
        p = p.child(empty_hint(l, "Solte apps aqui"));
    }
    p
}

/// "+3 dB", "−1.5 dB", "0 dB".
fn fmt_db(db: f32) -> String {
    if db.abs() < 0.05 {
        "0 dB".into()
    } else {
        let s = format!("{:+.1}", db).replace(".0", "").replace('-', "−");
        format!("{s} dB")
    }
}

fn band_name(freq: f32) -> String {
    if freq >= 1000.0 { format!("{} kHz", freq / 1000.0) } else { format!("{freq} Hz") }
}

/// The row that opens an output's equalizer and delay, saying what is set.
fn tuning_toggle(s: &State, l: &Look, lane: &Lane, n: usize) -> El {
    let id = lane.id;
    let open = s.tuning == Some(id);
    let eq_on = lane.eq.iter().any(|g| g.abs() >= 0.05);
    let summary = match (eq_on, lane.delay_ms >= 0.5) {
        (false, false) => "Equalizador e atraso".to_owned(),
        (true, false) => "EQ".to_owned(),
        (false, true) => format!("Atraso {:.0} ms", lane.delay_ms),
        (true, true) => format!("EQ · atraso {:.0} ms", lane.delay_ms),
    };
    let active = lane.dsp_active();
    row()
        .key(format!("tune-{id}"))
        .w_full()
        .h(28.0)
        .padding(6.0)
        .items_center()
        .justify_between()
        .radius(6.0)
        .hover_fill(l.panel_hi)
        .role("button")
        .label(format!("Equalizador e atraso da saída {n}: {summary}"))
        .expanded(open)
        .focusable(true)
        .on_press(move |s: &mut State| s.toggle_tuning(id))
        .child(text(summary).font(l.k.ty.small).color(if active { l.gold } else { l.k.c.text_muted }))
        .child(text(if open { "▴" } else { "▾" }).font(l.k.ty.small).color(l.k.c.text_faint))
}

/// Five band sliders, the delay, and a reset.
fn tuning_panel(l: &Look, lane: &Lane, n: usize, lane_w: f32) -> El {
    let k = &l.k;
    let id = lane.id;
    const LABEL_W: f32 = 46.0;
    const VALUE_W: f32 = 50.0;
    // Lane padding 14 × 2, panel padding 8 × 2, two gaps of 6.
    let slider_w = (lane_w - 28.0 - 16.0 - LABEL_W - VALUE_W - 12.0).max(60.0);
    let line = |name: String, slider: El, value: String, key: String| {
        row()
            .w_full()
            .items_center()
            .gap(6.0)
            .child(text(name).font(k.ty.small).color(k.c.text_muted).w(LABEL_W))
            .child(slider)
            .child(text(value).key(key).font(k.ty.small).color(k.c.text_base).w(VALUE_W))
    };
    let mut p = col()
        .key(format!("tuning-{id}"))
        .w_full()
        .gap(2.0)
        .padding(8.0)
        .radius(8.0)
        .fill(l.chip)
        .border(1.0, l.brass);
    for (i, band) in chambers_audio::dsp::BANDS.iter().enumerate() {
        let g = lane.eq[i];
        let name = band_name(band.freq);
        let slider = Slider::new(format!("eq-{id}-{i}"), g)
            .range(chambers_audio::dsp::GAIN_DB)
            .step(0.5)
            .label(format!("{name} na saída {n}"))
            .hide_label()
            .value_text(fmt_db(g))
            .control_size(ControlSize::Small)
            .width(slider_w)
            .on_change(move |s: &mut State, v: f32, done: bool| s.set_lane_eq(id, i, v, done))
            .build(k);
        p = p.child(line(name, slider, fmt_db(g), format!("eq-text-{id}-{i}")));
    }
    let delay = Slider::new(format!("delay-{id}"), lane.delay_ms)
        .range(chambers_audio::dsp::DELAY_MS)
        .step(1.0)
        .label(format!("Atraso da saída {n}"))
        .hide_label()
        .value_text(format!("{:.0} ms", lane.delay_ms))
        .control_size(ControlSize::Small)
        .width(slider_w)
        .on_change(move |s: &mut State, v: f32, done: bool| s.set_lane_delay(id, v, done))
        .build(k);
    p = p.child(el().h(4.0)).child(line(
        "Atraso".into(),
        delay,
        format!("{:.0} ms", lane.delay_ms),
        format!("delay-text-{id}"),
    ));
    let hint = if DSP_ON_ROUTES {
        text("Atrase a saída que chega antes.").font(k.ty.small).color(k.c.text_faint)
    } else {
        text("No Windows: só nos ecos daqui.").font(k.ty.small).color(l.candle)
    };
    p.child(el().h(4.0)).child(hint.w_full()).child(
        row().w_full().justify_end().child(
            Button::new("Zerar")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut State| s.reset_lane_dsp(id))
                .build(k)
                .key(format!("tune-reset-{id}")),
        ),
    )
}

fn add_lane(l: &Look) -> El {
    col()
        .w(132.0)
        .h_full()
        .center()
        .corners(ARCH)
        .border(1.0, l.brass)
        .border_dash(6.0, 5.0)
        .child(
            Button::new("Nova saída")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.add_lane())
                .build(&l.k)
                .key("add-lane"),
        )
}

fn empty_hint(l: &Look, msg: &str) -> El {
    el().w_full()
        .h(CHIP_H)
        .center()
        .radius(8.0)
        .border(1.0, l.brass)
        .border_dash(4.0, 4.0)
        .child(text(msg).font(l.k.ty.small).color(l.k.c.text_faint))
}

/// One chip per app and place: `app-<key>` in Sources, `app-<key>-in-<lane>` in an output.
fn chip_key(app: &str, lane: Option<u32>) -> String {
    let app = app.replace('/', "_");
    match lane {
        Some(id) => format!("app-{app}-in-{id}"),
        None => format!("app-{app}"),
    }
}

/// `echo`: the chip stands for a copy of the app's sound (it plays here besides its main
/// output), marked with a small serif "eco".
fn chip_body(l: &Look, app: &App, key: String, echo: bool) -> El {
    let streams = if app.streams > 1 { format!("{}×", app.streams) } else { String::new() };
    let voice = l.voice(&app.key);
    let mut chip = row()
        .key(key)
        .h(CHIP_H)
        .padding(10.0)
        .gap(9.0)
        .items_center()
        .radius(8.0)
        .fill(l.chip)
        .border(1.0, if echo { l.brass } else { l.k.c.border_muted })
        // A small flame: the dot plus a soft halo in the same tone.
        .child(el().size(9.0, 9.0).radius(4.5).fill(voice).shadow(0.0, 8.0, voice.alpha(0.6)))
        .child(text(app.name.clone()).font(l.k.ty.ui).color(l.k.c.text_base).truncate().grow(1.0));
    if echo {
        chip = chip.child(text("eco").font(l.echo()).color(l.gold.alpha(0.85)));
    }
    chip.child(text(streams).font(l.k.ty.small).color(l.k.c.text_faint))
}

fn chip(s: &State, cx: &mut Cx<State>, l: &Look, layer: &mut Vec<El>, app: &App, lane: Option<u32>) -> El {
    let key = chip_key(&app.key, lane);
    let origin = cx.window_layout(&key).map_or((0.0, 0.0), |r| (r[0], r[1]));
    // A moved chip dims where it was; a copied one stays (it keeps playing there).
    let dragging = s.drag.as_ref().is_some_and(|g| g.active && g.app == app.key && g.from == lane && !g.copy);
    let echo = lane.is_some_and(|id| s.is_echo(&app.key, id));

    let (drag_app, menu_app) = (app.key.clone(), app.key.clone());
    let place = match lane.and_then(|id| s.lane_index(id)) {
        Some(i) if echo => format!("eco na saída {}", roman(i + 1)),
        Some(i) => format!("saída {}", roman(i + 1)),
        None => "sem saída".into(),
    };
    let body = chip_body(l, app, key.clone(), echo)
        .w_full()
        .role("button")
        .label(format!("{}, {place}: arraste para outra saída, com Ctrl para tocar também nela", app.name))
        .focusable(true)
        .hover_fill(l.panel_hi)
        .opacity(if dragging { 0.3 } else { 1.0 })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let (x, y) = (origin.0 + d.start_x + d.dx, origin.1 + d.start_y + d.dy);
            let copy = tx.mods().ctrl || tx.mods().cmd;
            match d.phase {
                Phase::Down => s.drag_down(&drag_app, lane, x, y, (d.start_x, d.start_y), d.w),
                Phase::Move => {
                    if s.drag_move(x, y, copy) {
                        tx.elements_at(x, y, |s: &mut State, picked, _| {
                            s.drag_over(picked.iter().find_map(|p| p.data::<Target>().copied()));
                        });
                    }
                }
                Phase::Up => s.drag_up(d.cancelled(), copy),
            }
        })
        .on_secondary_press(move |s: &mut State, p: PointerPress, _: &mut Tx| {
            s.menu = Some((menu_app.clone(), lane, p));
        });

    let point = s.menu.as_ref().filter(|(a, at, _)| *a == app.key && *at == lane).map(|(_, _, p)| *p);
    let current = s.lanes_of(&app.key);
    let mut menu = context_menu(format!("menu-{key}"), body, point).on_close(|s: &mut State| s.menu = None);
    for (i, out) in s.lanes.iter().enumerate() {
        let dev = out.device.as_deref().and_then(|d| s.device(d)).map_or("sem dispositivo", |d| d.name.as_str());
        let (id, a) = (out.id, app.key.clone());
        let role = match current.iter().position(|x| *x == id) {
            Some(0) => " · principal",
            Some(_) => " · eco",
            None => "",
        };
        menu = menu.item(
            MenuItem::new(format!("Saída {} · {dev}{role}", roman(i + 1)))
                .key(format!("to-{id}"))
                .checked(current.contains(&id))
                .on_select(move |s: &mut State| {
                    s.menu = None;
                    s.toggle(&a, id);
                }),
        );
    }
    if !current.is_empty() {
        let a = app.key.clone();
        menu = menu.separator().item(MenuItem::new("Tirar de todas as saídas").key("to-none").on_select(
            move |s: &mut State| {
                s.menu = None;
                s.clear(&a);
            },
        ));
    }
    menu.build(&l.k, layer)
}
