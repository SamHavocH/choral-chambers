//! Choral Chambers' look: a dim stone hall lit by one candle. Warm charcoal,
//! old brass and parchment, a serif for names and numerals, arched panels.
//! Always dark: the palette is the identity, not a preference.

use rune::{Color, Family, TextStyle, oklch};
use rune_kit::{Kit, PaletteFocus, PaletteSeed};

/// Cormorant Garamond (SIL OFL 1.1, see assets/fonts/OFL.txt), variable weight.
pub const SERIF_FONT: &[u8] = include_bytes!("../assets/fonts/CormorantGaramond.ttf");
pub const SERIF: Family = Family::Named("Cormorant Garamond");

pub struct Look {
    pub k: Kit,
    /// Window background, top and bottom of its gradient.
    pub hall_top: Color,
    pub hall_bottom: Color,
    pub candle: Color,
    pub gold: Color,
    pub parchment: Color,
    pub panel: Color,
    pub panel_hi: Color,
    pub brass: Color,
    pub chip: Color,
}

pub fn look() -> Look {
    let ink = oklch(0.17, 0.012, 60.0);
    let parchment = oklch(0.9, 0.03, 85.0);
    let gold = oklch(0.76, 0.1, 82.0);
    let mut k = Kit::from_palette_focus(PaletteSeed { bg: ink, fg: parchment, accent: gold }, PaletteFocus::Accent);
    k.radius.md = 6.0;
    Look {
        hall_top: oklch(0.2, 0.018, 62.0),
        hall_bottom: oklch(0.12, 0.008, 60.0),
        candle: oklch(0.74, 0.13, 68.0),
        gold,
        parchment,
        panel: oklch(0.19, 0.014, 62.0).alpha(0.82),
        panel_hi: oklch(0.24, 0.03, 70.0).alpha(0.9),
        brass: gold.alpha(0.22),
        chip: oklch(0.23, 0.014, 62.0),
        k,
    }
}

impl Look {
    pub fn title(&self) -> TextStyle {
        TextStyle::new(30.0, 600.0).family(SERIF).tracking(2.0).variations("'wght' 600")
    }

    /// Section names ("Vozes", "Câmara II").
    pub fn heading(&self) -> TextStyle {
        TextStyle::new(19.0, 600.0).family(SERIF).tracking(0.6).variations("'wght' 600")
    }

    /// The small italic "eco" on a chip that plays a copy of an app.
    pub fn echo(&self) -> TextStyle {
        TextStyle::new(15.0, 500.0).family(SERIF).italic().variations("'wght' 500")
    }

    /// Candle tones for the app dots, picked by a hash of the app key.
    pub fn voice(&self, key: &str) -> Color {
        const TONES: [(f32, f32, f32); 6] = [
            (0.78, 0.11, 80.0),  // gilt
            (0.7, 0.08, 20.0),   // rose
            (0.74, 0.06, 145.0), // moss
            (0.88, 0.03, 90.0),  // ivory
            (0.67, 0.1, 45.0),   // copper
            (0.7, 0.05, 240.0),  // dusk
        ];
        let h = key.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
        let (l, c, hue) = TONES[(h % TONES.len() as u32) as usize];
        oklch(l, c, hue)
    }
}

pub fn roman(n: usize) -> &'static str {
    ["I", "II", "III", "IV", "V"].get(n.wrapping_sub(1)).copied().unwrap_or("?")
}
