//! The colours of a profile whose owner picked two (Nitro), worked out as
//! Discord's web client does.

/// Red, green and blue, each from 0 to 1.
pub(crate) type Rgb = [f32; 3];

pub(crate) fn rgb(color: u32) -> Rgb {
    [16, 8, 0].map(|shift| ((color >> shift) & 0xff) as f32 / 255.0)
}

pub(crate) fn number(color: Rgb) -> u32 {
    color.iter().fold(0, |all, part| (all << 8) | (part.clamp(0.0, 1.0) * 255.0).round() as u32)
}

pub(crate) fn rgba(color: Rgb) -> gtk::gdk::RGBA {
    gtk::gdk::RGBA::new(color[0], color[1], color[2], 1.0)
}

fn linear(part: f32) -> f32 {
    if part <= 0.040_45 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
}

fn curved(part: f32) -> f32 {
    if part <= 0.003_130_8 { part * 12.92 } else { 1.055 * part.powf(1.0 / 2.4) - 0.055 }
}

fn times(rows: [[f32; 3]; 3], by: [f32; 3]) -> [f32; 3] {
    rows.map(|row| row[0] * by[0] + row[1] * by[1] + row[2] * by[2])
}

fn luminance(color: Rgb) -> f32 {
    let [red, green, blue] = color.map(linear);
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

pub(crate) fn contrast(one: Rgb, other: Rgb) -> f32 {
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

const WHITE_POINT: [f32; 3] = [0.950_47, 1.0, 1.088_83];

fn to_lab(color: Rgb) -> [f32; 3] {
    let xyz = times(
        [[0.412_456_4, 0.357_576_1, 0.180_437_5], [0.212_672_9, 0.715_152_2, 0.072_175], [0.019_333_9, 0.119_192, 0.950_304_1]],
        color.map(linear),
    );
    let bent = |n: usize| {
        let part = xyz[n] / WHITE_POINT[n];
        if part > 0.008_856_452 { part.cbrt() } else { part / 0.128_418_55 + 4.0 / 29.0 }
    };
    let (x, y, z) = (bent(0), bent(1), bent(2));
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

fn from_lab([light, a, b]: [f32; 3]) -> Rgb {
    let y = (light + 16.0) / 116.0;
    let straight = |part: f32| if part > 0.206_896_55 { part.powi(3) } else { 0.128_418_55 * (part - 4.0 / 29.0) };
    let xyz = [
        straight(y + a / 500.0) * WHITE_POINT[0],
        straight(y) * WHITE_POINT[1],
        straight(y - b / 200.0) * WHITE_POINT[2],
    ];
    times(
        [[3.240_454_2, -1.537_138_5, -0.498_531_4], [-0.969_266, 1.876_010_8, 0.041_556], [0.055_643_4, -0.204_025_9, 1.057_225_2]],
        xyz,
    )
    .map(|part| curved(part).clamp(0.0, 1.0))
}

fn to_oklab(color: Rgb) -> [f32; 3] {
    let cones = times(
        [[0.412_221_46, 0.536_332_55, 0.051_445_995], [0.211_903_5, 0.680_699_5, 0.107_396_96], [0.088_302_46, 0.281_718_85, 0.629_978_7]],
        color.map(linear),
    )
    .map(f32::cbrt);
    times(
        [[0.210_454_26, 0.793_617_8, -0.004_072_047], [1.977_998_5, -2.428_592_2, 0.450_593_7], [0.025_904_037, 0.782_771_77, -0.808_675_77]],
        cones,
    )
}

fn from_oklab(lab: [f32; 3]) -> Rgb {
    let cones = times(
        [[1.0, 0.396_337_78, 0.215_803_76], [1.0, -0.105_561_346, -0.063_854_17], [1.0, -0.089_484_18, -1.291_485_5]],
        lab,
    )
    .map(|part| part.powi(3));
    times(
        [[4.076_741_7, -3.307_711_6, 0.230_969_94], [-1.268_438, 2.609_757_4, -0.341_319_38], [-0.004_196_086_3, -0.703_418_6, 1.707_614_7]],
        cones,
    )
    .map(|part| curved(part).clamp(0.0, 1.0))
}

/// Hue (0 to 360), saturation and lightness (0 to 1).
pub(crate) fn to_hsl(color: Rgb) -> [f32; 3] {
    let most = color.iter().copied().fold(0.0, f32::max);
    let least = color.iter().copied().fold(1.0, f32::min);
    let (light, spread) = ((most + least) / 2.0, most - least);
    if spread <= f32::EPSILON {
        return [0.0, 0.0, light];
    }
    let [red, green, blue] = color;
    let hue = if most == red {
        (green - blue) / spread
    } else if most == green {
        (blue - red) / spread + 2.0
    } else {
        (red - green) / spread + 4.0
    };
    [(hue * 60.0).rem_euclid(360.0), spread / (1.0 - (2.0 * light - 1.0).abs()), light]
}

pub(crate) fn from_hsl([hue, full, light]: [f32; 3]) -> Rgb {
    let reach = full * light.min(1.0 - light);
    [0.0, 8.0, 4.0].map(|n| {
        let at = (n + hue / 30.0) % 12.0;
        light - reach * (at - 3.0).min(9.0 - at).clamp(-1.0, 1.0)
    })
}

/// `color`, darker or brighter by the step the web client takes at once,
/// until text of `against` on it (or it on that) is `least` apart from it and
/// not much more.
fn stand_out(color: Rgb, against: Rgb, least: f32) -> Rgb {
    let (step, most, bright) = (18.0, least + 3.0, luminance(against));
    let mut color = color;
    for _ in 0..100 {
        let apart = contrast(color, against);
        if (least..=most).contains(&apart) {
            break;
        }
        let brighter = luminance(color) > bright;
        let [light, a, b] = to_lab(color);
        let away = if brighter { step } else { -step };
        let next = if apart < least { light + away } else { light - away };
        if !(0.0..=100.0).contains(&next) {
            break;
        }
        color = from_lab([next, a, b]);
    }
    color
}

/// `color` as text that can be read on a background this dark or light.
pub(crate) fn readable(color: u32, dark: bool, least: f32) -> u32 {
    let back = if dark { rgb(0x1f_1f23) } else { rgb(0xfb_fbfb) };
    if contrast(rgb(color), back) >= least {
        return color;
    }
    let mut lab = to_lab(rgb(color));
    while contrast(from_lab(lab), back) < least && (0.0..=100.0).contains(&lab[0]) {
        lab[0] += if dark { 4.0 } else { -4.0 };
    }
    number(from_lab(lab))
}

/// Black or white, `share` of it and otherwise `color`, over `under`.
fn veiled(color: Rgb, veil: f32, share: f32, under: Rgb) -> Rgb {
    const VEIL: f32 = 0.6;
    let own = 1.0 - share;
    let alpha = VEIL * share + own;
    let (veil, lab) = (to_oklab([veil; 3]), to_oklab(color));
    let mixed: [f32; 3] = std::array::from_fn(|n| (veil[n] * VEIL * share + lab[n] * own) / alpha);
    let mixed = from_oklab(mixed);
    std::array::from_fn(|n| mixed[n] * alpha + under[n] * (1.0 - alpha))
}

/// The colours of a profile's parts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ProfileColors {
    /// Dark text on light, else the other way round.
    pub light: bool,
    /// The card, beside the banner and at its end.
    pub card: [Rgb; 2],
    /// What the card lies on, at the top and 300 pixels below that.
    pub window: [Rgb; 2],
    /// The main button.
    pub button: Rgb,
}

impl ProfileColors {
    pub(crate) fn of(primary: u32, secondary: u32) -> Self {
        let (primary, secondary) = (rgb(primary), rgb(secondary));
        let light = 0.299 * primary[0] + 0.587 * primary[1] + 0.114 * primary[2] >= 0.5;
        let veil = if light { 1.0 } else { 0.0 };
        let (one, other) = (to_lab(primary), to_lab(secondary));
        let middle = from_lab(std::array::from_fn(|n| (one[n] + other[n]) / 2.0));
        let [hue, full, lightness] = to_hsl(middle);
        let window = from_hsl([hue, full, if light { lightness.clamp(0.8, 1.0) } else { lightness.clamp(0.0, 0.1) }]);
        Self {
            light,
            card: [veiled(primary, veil, 1.0, primary), veiled(secondary, veil, 1.0, secondary)],
            window: [veiled(window, veil, 0.8, window), veiled(window, veil, 0.2, window)],
            button: stand_out(primary, [1.0; 3], 7.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(one: Rgb, other: Rgb) -> bool {
        one.iter().zip(other).all(|(one, other)| (one - other).abs() < 0.01)
    }

    #[test]
    fn colours_come_back_from_each_way_of_writing_them() {
        for color in [0xff0000, 0x12ab7f, 0x808080, 0x000000, 0xffffff, 0x8a0f44] {
            let color = rgb(color);
            assert!(close(from_lab(to_lab(color)), color), "{color:?}");
            assert!(close(from_oklab(to_oklab(color)), color), "{color:?}");
            assert!(close(from_hsl(to_hsl(color)), color), "{color:?}");
        }
        assert_eq!(number(rgb(0x12ab7f)), 0x12ab7f);
    }

    #[test]
    fn a_profile_is_darkened_and_its_button_can_be_read() {
        let colors = ProfileColors::of(0xe4_0060, 0x20_b0a0);
        assert!(!colors.light);
        // Six tenths black.
        assert!(close(colors.card[0], rgb(0xe4_0060).map(|part| part * 0.4)), "{colors:?}");
        for (one, light) in [(0xe4_0060, false), (0xff_ffff, true), (0x00_0000, false), (0xff_ff00, true), (0x58_65f2, false)] {
            let colors = ProfileColors::of(one, 0x33_4455);
            let apart = contrast(colors.button, [1.0; 3]);
            assert_eq!(colors.light, light, "{one:x}");
            assert!(apart >= 6.9, "{one:x}: {apart}");
            // Text on the card and beside it.
            let text = if light { [0.0; 3] } else { [1.0; 3] };
            for back in colors.card.into_iter().chain(colors.window) {
                assert!(contrast(text, back) > 4.0, "{one:x} {back:?}");
            }
        }
    }

    #[test]
    fn a_name_too_dark_to_read_is_made_brighter() {
        assert_eq!(readable(0xff_ffff, true, 2.5), 0xff_ffff);
        let shown = readable(0x10_1040, true, 2.5);
        assert!(contrast(rgb(shown), rgb(0x1f_1f23)) >= 2.5);
        let shown = readable(0xff_ffc0, false, 2.5);
        assert!(contrast(rgb(shown), rgb(0xfb_fbfb)) >= 2.4);
    }
}
