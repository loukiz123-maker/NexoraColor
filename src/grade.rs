//! Colour grade model shared by the preview, the export and the NexoraStudio bridge.
//!
//! The pipeline is 8-bit sRGB, the same domain NexoraStudio grades in
//! (`apply_grade` in its `media.rs`). The stage order below is deliberate: when the
//! NexoraColor-only extras (levels, exposure, temperature/tint, vibrance) are neutral,
//! [`Grade::apply`] produces exactly the same numbers as NexoraStudio's `apply_grade`,
//! which is what makes "передать в NexoraStudio" predictable instead of approximate
//! for the fields both applications share.
//!
//! Stage order: levels → exposure (linear light) → temperature/tint → contrast →
//! brightness → saturation → vibrance → lift/gamma/gain + shadows/midtones/highlights.

use crate::json::Value;

/// BT.709 luma coefficients, identical to NexoraStudio.
pub const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

pub const EXPOSURE_MIN: f32 = -3.0;
pub const EXPOSURE_MAX: f32 = 3.0;
/// Symmetric range for brightness, shadows/midtones/highlights, vibrance, temperature,
/// tint and the three colour wheels.
pub const OFFSET_LIMIT: f32 = 1.0;
/// Range for contrast and saturation, where `1.0` means "unchanged".
pub const SCALE_MIN: f32 = 0.0;
pub const SCALE_MAX: f32 = 3.0;

/// Channel gain applied per unit of temperature; `+1` makes red 25 % stronger and blue 25 % weaker.
pub const TEMPERATURE_GAIN: f32 = 0.25;
/// Red/blue gain applied per unit of tint (magenta direction).
pub const TINT_GAIN_RB: f32 = 0.10;
/// Green attenuation applied per unit of tint.
pub const TINT_GAIN_G: f32 = 0.20;

const NEUTRAL_EPSILON: f32 = 0.0005;

/// Returns `fallback` for NaN/infinity, otherwise the value clamped into `min..=max`.
pub fn clamp_finite(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

/// sRGB electro-optical transfer function (IEC 61966-2-1) on a clamped input.
#[inline]
pub fn srgb_to_linear(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// Inverse of [`srgb_to_linear`], clamped into `0..=1`.
#[inline]
pub fn linear_to_srgb(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        (1.055 * value.powf(1.0 / 2.4) - 0.055).clamp(0.0, 1.0)
    }
}

#[inline]
pub fn luma(rgb: [f32; 3]) -> f32 {
    LUMA[0] * rgb[0] + LUMA[1] * rgb[1] + LUMA[2] * rgb[2]
}

/// Per-channel white-balance gains for temperature (warm/cool) and tint (green/magenta).
#[inline]
pub fn white_balance_gains(temperature: f32, tint: f32) -> [f32; 3] {
    let temperature = clamp_finite(temperature, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0);
    let tint = clamp_finite(tint, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0);
    [
        (1.0 + TEMPERATURE_GAIN * temperature + TINT_GAIN_RB * tint).clamp(0.05, 4.0),
        (1.0 - TINT_GAIN_G * tint).clamp(0.05, 4.0),
        (1.0 - TEMPERATURE_GAIN * temperature + TINT_GAIN_RB * tint).clamp(0.05, 4.0),
    ]
}

/// Input/output levels (a NexoraColor-only stage; NexoraStudio has no equivalent).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub black_in: f32,
    pub white_in: f32,
    pub gamma: f32,
    pub black_out: f32,
    pub white_out: f32,
}

impl Default for Levels {
    fn default() -> Self {
        Self {
            black_in: 0.0,
            white_in: 1.0,
            gamma: 1.0,
            black_out: 0.0,
            white_out: 1.0,
        }
    }
}

impl Levels {
    pub fn sanitized(self) -> Self {
        let black_in = clamp_finite(self.black_in, 0.0, 0.99, 0.0);
        let white_in = clamp_finite(self.white_in, 0.01, 1.0, 1.0).max(black_in + 0.001);
        let gamma = clamp_finite(self.gamma, 0.1, 10.0, 1.0);
        let white_out = clamp_finite(self.white_out, 0.01, 1.0, 1.0);
        let black_out = clamp_finite(self.black_out, 0.0, 0.99, 0.0).min(white_out - 0.001);
        Self {
            black_in,
            white_in,
            gamma,
            black_out: black_out.max(0.0),
            white_out,
        }
    }

    pub fn is_neutral(&self) -> bool {
        self.black_in.abs() <= NEUTRAL_EPSILON
            && (self.white_in - 1.0).abs() <= NEUTRAL_EPSILON
            && (self.gamma - 1.0).abs() <= NEUTRAL_EPSILON
            && self.black_out.abs() <= NEUTRAL_EPSILON
            && (self.white_out - 1.0).abs() <= NEUTRAL_EPSILON
    }

    #[inline]
    pub fn map(&self, value: f32) -> f32 {
        let span = (self.white_in - self.black_in).max(0.001);
        let normalized = ((value - self.black_in) / span).clamp(0.0, 1.0);
        let shaped = if (self.gamma - 1.0).abs() <= NEUTRAL_EPSILON {
            normalized
        } else {
            normalized.powf(1.0 / self.gamma)
        };
        (self.black_out + shaped * (self.white_out - self.black_out)).clamp(0.0, 1.0)
    }
}

/// One colour grade. Every field is validated by [`Grade::sanitized`] before use, so a
/// NaN or an out-of-range value from a slider, a preset or a hand-edited file can never
/// reach the pixel pipeline unchecked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grade {
    pub exposure: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub temperature: f32,
    pub tint: f32,
    pub shadows: f32,
    pub midtones: f32,
    pub highlights: f32,
    pub lift: [f32; 3],
    pub gamma: [f32; 3],
    pub gain: [f32; 3],
    pub levels: Levels,
}

impl Default for Grade {
    fn default() -> Self {
        Self::neutral()
    }
}

impl Grade {
    pub fn neutral() -> Self {
        Self {
            exposure: 0.0,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            vibrance: 0.0,
            temperature: 0.0,
            tint: 0.0,
            shadows: 0.0,
            midtones: 0.0,
            highlights: 0.0,
            lift: [0.0; 3],
            gamma: [0.0; 3],
            gain: [0.0; 3],
            levels: Levels::default(),
        }
    }

    /// Clamps every field into its documented range and replaces NaN/infinity with the
    /// neutral value of that field.
    pub fn sanitized(self) -> Self {
        Self {
            exposure: clamp_finite(self.exposure, EXPOSURE_MIN, EXPOSURE_MAX, 0.0),
            brightness: clamp_finite(self.brightness, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0),
            contrast: clamp_finite(self.contrast, SCALE_MIN, SCALE_MAX, 1.0),
            saturation: clamp_finite(self.saturation, SCALE_MIN, SCALE_MAX, 1.0),
            vibrance: clamp_finite(self.vibrance, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0),
            temperature: clamp_finite(self.temperature, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0),
            tint: clamp_finite(self.tint, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0),
            shadows: clamp_finite(self.shadows, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0),
            midtones: clamp_finite(self.midtones, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0),
            highlights: clamp_finite(self.highlights, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0),
            lift: self.lift.map(|value| {
                clamp_finite(value, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0)
            }),
            gamma: self.gamma.map(|value| {
                clamp_finite(value, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0)
            }),
            gain: self.gain.map(|value| {
                clamp_finite(value, -OFFSET_LIMIT, OFFSET_LIMIT, 0.0)
            }),
            levels: self.levels.sanitized(),
        }
    }

    /// True when the grade cannot change a single pixel.
    pub fn is_neutral(&self) -> bool {
        self.exposure.abs() <= NEUTRAL_EPSILON
            && self.brightness.abs() <= NEUTRAL_EPSILON
            && (self.contrast - 1.0).abs() <= NEUTRAL_EPSILON
            && (self.saturation - 1.0).abs() <= NEUTRAL_EPSILON
            && self.vibrance.abs() <= NEUTRAL_EPSILON
            && self.temperature.abs() <= NEUTRAL_EPSILON
            && self.tint.abs() <= NEUTRAL_EPSILON
            && self.shadows.abs() <= NEUTRAL_EPSILON
            && self.midtones.abs() <= NEUTRAL_EPSILON
            && self.highlights.abs() <= NEUTRAL_EPSILON
            && self.lift.iter().all(|value| value.abs() <= NEUTRAL_EPSILON)
            && self.gamma.iter().all(|value| value.abs() <= NEUTRAL_EPSILON)
            && self.gain.iter().all(|value| value.abs() <= NEUTRAL_EPSILON)
            && self.levels.is_neutral()
    }

    /// Applies the grade to one normalized sRGB pixel. Allocation free; safe for hot loops.
    #[inline]
    pub fn apply(&self, input: [f32; 3]) -> [f32; 3] {
        let mut rgb = input;
        if !self.levels.is_neutral() {
            for value in &mut rgb {
                *value = self.levels.map(*value);
            }
        }
        if self.exposure != 0.0 {
            let factor = self.exposure.exp2();
            for value in &mut rgb {
                *value = linear_to_srgb(srgb_to_linear(*value) * factor);
            }
        }
        if self.temperature != 0.0 || self.tint != 0.0 {
            let gains = white_balance_gains(self.temperature, self.tint);
            for (channel, value) in rgb.iter_mut().enumerate() {
                *value = (*value * gains[channel]).clamp(0.0, 1.0);
            }
        }
        // Same arithmetic as NexoraStudio's `apply_grade` from here on.
        for value in &mut rgb {
            *value = ((*value - 0.5) * self.contrast + 0.5 + self.brightness).clamp(0.0, 1.0);
        }
        let base = luma(rgb);
        for value in &mut rgb {
            *value = (base + (*value - base) * self.saturation).clamp(0.0, 1.0);
        }
        if self.vibrance != 0.0 {
            let base = luma(rgb);
            let chroma = rgb[0].max(rgb[1]).max(rgb[2]) - rgb[0].min(rgb[1]).min(rgb[2]);
            let factor = (1.0 + self.vibrance * (1.0 - chroma).clamp(0.0, 1.0)).clamp(0.0, 4.0);
            for value in &mut rgb {
                *value = (base + (*value - base) * factor).clamp(0.0, 1.0);
            }
        }
        let base = luma(rgb);
        let shadows = 1.0 - base;
        let midtones = (1.0 - (2.0 * base - 1.0).abs()).max(0.0);
        let highlights = base;
        for (channel, value) in rgb.iter_mut().enumerate() {
            *value = (*value
                + (self.lift[channel] + self.shadows) * shadows
                + (self.gamma[channel] + self.midtones) * midtones
                + (self.gain[channel] + self.highlights) * highlights)
                .clamp(0.0, 1.0);
        }
        rgb
    }
}

/// Converts one normalized channel into the 8-bit value written to PNG.
#[inline]
pub fn channel_to_u8(value: f32) -> u8 {
    if !value.is_finite() {
        return 0;
    }
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Blends `to` into `from`; `amount` is clamped into `0..=1`, NaN behaves as `0`.
#[inline]
pub fn lerp(from: f32, to: f32, amount: f32) -> f32 {
    let amount = clamp_finite(amount, 0.0, 1.0, 0.0);
    from + (to - from) * amount
}

/// Per-field blend between two grades; used for strength-limited auto colour.
pub fn blend_neutral_to(target: &Grade, strength: f32) -> Grade {
    let neutral = Grade::neutral();
    let amount = clamp_finite(strength, 0.0, 1.0, 0.0);
    let mut blended = *target;
    blended.exposure = lerp(neutral.exposure, target.exposure, amount);
    blended.brightness = lerp(neutral.brightness, target.brightness, amount);
    blended.contrast = lerp(neutral.contrast, target.contrast, amount);
    blended.saturation = lerp(neutral.saturation, target.saturation, amount);
    blended.vibrance = lerp(neutral.vibrance, target.vibrance, amount);
    blended.temperature = lerp(neutral.temperature, target.temperature, amount);
    blended.tint = lerp(neutral.tint, target.tint, amount);
    blended.shadows = lerp(neutral.shadows, target.shadows, amount);
    blended.midtones = lerp(neutral.midtones, target.midtones, amount);
    blended.highlights = lerp(neutral.highlights, target.highlights, amount);
    for channel in 0..3 {
        blended.lift[channel] = lerp(0.0, target.lift[channel], amount);
        blended.gamma[channel] = lerp(0.0, target.gamma[channel], amount);
        blended.gain[channel] = lerp(0.0, target.gain[channel], amount);
    }
    let levels = target.levels.sanitized();
    blended.levels = Levels {
        black_in: lerp(0.0, levels.black_in, amount),
        white_in: lerp(1.0, levels.white_in, amount),
        gamma: lerp(1.0, levels.gamma, amount),
        black_out: lerp(0.0, levels.black_out, amount),
        white_out: lerp(1.0, levels.white_out, amount),
    }
    .sanitized();
    blended.sanitized()
}

/// Rounds a number to six decimals and normalizes `-0.0` to `0.0`.
///
/// Presets, transfer documents and status lines stay readable, and a value written and
/// read back compares equal instead of exposing the full `f32` expansion.
pub fn round6(value: f64) -> f64 {
    if !value.is_finite() {
        return value;
    }
    let rounded = (value * 1_000_000.0).round() / 1_000_000.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// JSON number rounded to six decimals.
///
/// Six decimals are enough for every value this program stores and they keep preset
/// files readable instead of exposing the full `f32` expansion of e.g. `0.3`.
/// Non-finite numbers are handed to the writer unchanged so it can reject them loudly.
pub fn json_number(value: f64) -> Value {
    if !value.is_finite() {
        // Handed to the writer unchanged so it can reject the document loudly.
        return Value::Number(value);
    }
    Value::number(round6(value))
}

fn json_number32(value: f32) -> Value {
    json_number(f64::from(value))
}

/// Serializes the grade into the stable preset schema (key order is fixed).
pub fn to_value(grade: &Grade) -> Value {
    Value::Object(vec![
        ("exposure".to_owned(), json_number32(grade.exposure)),
        ("brightness".to_owned(), json_number32(grade.brightness)),
        ("contrast".to_owned(), json_number32(grade.contrast)),
        ("saturation".to_owned(), json_number32(grade.saturation)),
        ("vibrance".to_owned(), json_number32(grade.vibrance)),
        ("temperature".to_owned(), json_number32(grade.temperature)),
        ("tint".to_owned(), json_number32(grade.tint)),
        ("shadows".to_owned(), json_number32(grade.shadows)),
        ("midtones".to_owned(), json_number32(grade.midtones)),
        ("highlights".to_owned(), json_number32(grade.highlights)),
        ("lift".to_owned(), triple_to_value(grade.lift)),
        ("gamma".to_owned(), triple_to_value(grade.gamma)),
        ("gain".to_owned(), triple_to_value(grade.gain)),
        (
            "levels".to_owned(),
            Value::Object(vec![
                (
                    "black_in".to_owned(),
                    json_number32(grade.levels.black_in),
                ),
                (
                    "white_in".to_owned(),
                    json_number32(grade.levels.white_in),
                ),
                ("gamma".to_owned(), json_number32(grade.levels.gamma)),
                (
                    "black_out".to_owned(),
                    json_number32(grade.levels.black_out),
                ),
                (
                    "white_out".to_owned(),
                    json_number32(grade.levels.white_out),
                ),
            ]),
        ),
    ])
}

fn triple_to_value(values: [f32; 3]) -> Value {
    Value::Array(values.iter().map(|value| json_number32(*value)).collect())
}

fn read_number(
    object: &[(String, Value)],
    key: &str,
    path: &str,
) -> Result<Option<f32>, String> {
    match object.iter().find(|(name, _)| name == key) {
        None => Ok(None),
        Some((_, value)) => match value.as_f64() {
            Some(number) => {
                if number.abs() > f64::from(f32::MAX) {
                    Err(format!("{path}.{key}: число вне допустимого диапазона"))
                } else {
                    Ok(Some(number as f32))
                }
            }
            None => Err(format!("{path}.{key}: ожидается число")),
        },
    }
}

fn read_triple(
    object: &[(String, Value)],
    key: &str,
    path: &str,
) -> Result<Option<[f32; 3]>, String> {
    let Some(value) = object.iter().find(|(name, _)| name == key).map(|(_, v)| v) else {
        return Ok(None);
    };
    let Some(items) = value.as_array() else {
        return Err(format!("{path}.{key}: ожидается массив из трёх чисел"));
    };
    if items.len() != 3 {
        return Err(format!(
            "{path}.{key}: ожидается три числа, получено {}",
            items.len()
        ));
    }
    let mut out = [0f32; 3];
    for (channel, item) in items.iter().enumerate() {
        let Some(number) = item.as_f64() else {
            return Err(format!("{path}.{key}[{channel}]: ожидается число"));
        };
        if number.abs() > f64::from(f32::MAX) {
            return Err(format!(
                "{path}.{key}[{channel}]: число вне допустимого диапазона"
            ));
        }
        out[channel] = number as f32;
    }
    Ok(Some(out))
}

/// Reads a grade out of a JSON object, returning it together with migration warnings.
/// Unknown keys are reported instead of silently dropped, and out-of-range values are
/// clamped by [`Grade::sanitized`] with a warning rather than rejected.
pub fn from_value(value: &Value, path: &str) -> Result<(Grade, Vec<String>), String> {
    let Some(object) = value.as_object() else {
        return Err(format!("{path}: ожидается объект с параметрами цвета"));
    };
    let mut grade = Grade::neutral();
    let mut warnings = Vec::new();
    let known = [
        "exposure",
        "brightness",
        "contrast",
        "saturation",
        "vibrance",
        "temperature",
        "tint",
        "shadows",
        "midtones",
        "highlights",
        "lift",
        "gamma",
        "gain",
        "levels",
    ];
    for (key, _) in object {
        if !known.contains(&key.as_str()) {
            warnings.push(format!("{path}.{key}: неизвестное поле пропущено"));
        }
    }
    if let Some(value) = read_number(object, "exposure", path)? {
        grade.exposure = value;
    }
    if let Some(value) = read_number(object, "brightness", path)? {
        grade.brightness = value;
    }
    if let Some(value) = read_number(object, "contrast", path)? {
        grade.contrast = value;
    }
    if let Some(value) = read_number(object, "saturation", path)? {
        grade.saturation = value;
    }
    if let Some(value) = read_number(object, "vibrance", path)? {
        grade.vibrance = value;
    }
    if let Some(value) = read_number(object, "temperature", path)? {
        grade.temperature = value;
    }
    if let Some(value) = read_number(object, "tint", path)? {
        grade.tint = value;
    }
    if let Some(value) = read_number(object, "shadows", path)? {
        grade.shadows = value;
    }
    if let Some(value) = read_number(object, "midtones", path)? {
        grade.midtones = value;
    }
    if let Some(value) = read_number(object, "highlights", path)? {
        grade.highlights = value;
    }
    if let Some(value) = read_triple(object, "lift", path)? {
        grade.lift = value;
    }
    if let Some(value) = read_triple(object, "gamma", path)? {
        grade.gamma = value;
    }
    if let Some(value) = read_triple(object, "gain", path)? {
        grade.gain = value;
    }
    if let Some(levels) = object.iter().find(|(name, _)| name == "levels").map(|(_, v)| v) {
        let Some(levels_object) = levels.as_object() else {
            return Err(format!("{path}.levels: ожидается объект"));
        };
        for (key, _) in levels_object {
            if !["black_in", "white_in", "gamma", "black_out", "white_out"].contains(&key.as_str()) {
                warnings.push(format!("{path}.levels.{key}: неизвестное поле пропущено"));
            }
        }
        let levels_path = format!("{path}.levels");
        if let Some(value) = read_number(levels_object, "black_in", &levels_path)? {
            grade.levels.black_in = value;
        }
        if let Some(value) = read_number(levels_object, "white_in", &levels_path)? {
            grade.levels.white_in = value;
        }
        if let Some(value) = read_number(levels_object, "gamma", &levels_path)? {
            grade.levels.gamma = value;
        }
        if let Some(value) = read_number(levels_object, "black_out", &levels_path)? {
            grade.levels.black_out = value;
        }
        if let Some(value) = read_number(levels_object, "white_out", &levels_path)? {
            grade.levels.white_out = value;
        }
    }
    let sanitized = grade.sanitized();
    if sanitized != grade {
        warnings.push(format!(
            "{path}: значения вне диапазонов были ограничены"
        ));
    }
    Ok((sanitized, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Literal copy of NexoraStudio `media.rs::apply_grade` (main @ f679084).
    fn studio_apply_grade(rgba: &mut [u8], grade: &Grade) {
        for pixel in rgba.chunks_exact_mut(4) {
            let mut rgb = [
                pixel[0] as f32 / 255.0,
                pixel[1] as f32 / 255.0,
                pixel[2] as f32 / 255.0,
            ];
            for value in &mut rgb {
                *value = ((*value - 0.5) * grade.contrast + 0.5 + grade.brightness).clamp(0.0, 1.0);
            }
            let first = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
            for value in &mut rgb {
                *value = (first + (*value - first) * grade.saturation).clamp(0.0, 1.0);
            }
            let second = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
            for channel in 0..3 {
                let shadows = 1.0 - second;
                let highlights = second;
                let midtones = (1.0 - (2.0 * second - 1.0).abs()).max(0.0);
                rgb[channel] = (rgb[channel]
                    + grade.lift[channel] * shadows
                    + grade.gamma[channel] * midtones
                    + grade.gain[channel] * highlights)
                    .clamp(0.0, 1.0);
                pixel[channel] = (rgb[channel] * 255.0).round() as u8;
            }
        }
    }

    fn probe_pixels() -> Vec<u8> {
        let mut pixels = Vec::new();
        for value in [0u8, 1, 8, 33, 64, 96, 128, 160, 200, 250, 255] {
            for second in [0u8, 45, 128, 210, 255] {
                for third in [0u8, 17, 128, 255] {
                    pixels.extend_from_slice(&[value, second, third, 200]);
                }
            }
        }
        pixels
    }

    #[test]
    fn shared_subset_matches_nexorastudio_exactly() {
        let mut cases = Vec::new();
        for brightness in [-0.4f32, -0.1, 0.0, 0.15, 0.5] {
            for contrast in [0.0f32, 0.7, 1.0, 1.6, 3.0] {
                for saturation in [0.0f32, 0.5, 1.0, 2.0, 3.0] {
                    let mut grade = Grade::neutral();
                    grade.brightness = brightness;
                    grade.contrast = contrast;
                    grade.saturation = saturation;
                    grade.lift = [0.05, -0.02, 0.0];
                    grade.gamma = [0.0, 0.03, -0.04];
                    grade.gain = [-0.03, 0.0, 0.06];
                    cases.push(grade);
                }
            }
        }
        cases.push(Grade::neutral());
        for grade in cases {
            let mut expected = probe_pixels();
            studio_apply_grade(&mut expected, &grade);
            let source = probe_pixels();
            for (index, chunk) in source.chunks_exact(4).enumerate() {
                let normalized = [
                    chunk[0] as f32 / 255.0,
                    chunk[1] as f32 / 255.0,
                    chunk[2] as f32 / 255.0,
                ];
                let result = grade.apply(normalized);
                for channel in 0..3 {
                    assert_eq!(
                        channel_to_u8(result[channel]),
                        expected[index * 4 + channel],
                        "channel {channel} pixel {index} grade {grade:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn neutral_grade_is_an_identity() {
        let grade = Grade::neutral().sanitized();
        assert!(grade.is_neutral());
        for value in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
            for channel in grade.apply([value; 3]) {
                assert!((channel - value).abs() < 1e-6, "{channel} != {value}");
            }
            assert_eq!(
                (grade.apply([value; 3])).map(channel_to_u8),
                [value; 3].map(channel_to_u8)
            );
        }
    }

    #[test]
    fn exposure_halves_and_doubles_in_linear_light() {
        let mut grade = Grade::neutral();
        grade.exposure = 1.0;
        let brighter = grade.apply([0.5, 0.5, 0.5])[0];
        assert!(brighter > 0.5 && brighter < 1.0);
        grade.exposure = -1.0;
        let darker = grade.apply([0.5, 0.5, 0.5])[0];
        assert!(darker < 0.5 && darker > 0.0);
        // One stop up then one stop down returns to the original sRGB value.
        grade.exposure = 1.0;
        let up = grade.apply([0.25, 0.25, 0.25])[0];
        grade.exposure = -1.0;
        let down = linear_to_srgb(srgb_to_linear(up) * 0.5);
        assert!((down - 0.25).abs() < 0.002, "{down}");
    }

    #[test]
    fn white_balance_moves_expected_channels() {
        let warm = white_balance_gains(0.6, 0.0);
        assert!(warm[0] > 1.0 && (warm[2] < 1.0) && (warm[1] - 1.0).abs() < 1e-6);
        let magenta = white_balance_gains(0.0, 0.5);
        assert!(magenta[1] < 1.0 && magenta[0] > 1.0 && magenta[2] > 1.0);
    }

    #[test]
    fn sanitize_blocks_nan_and_out_of_range_values() {
        let grade = Grade {
            exposure: f32::NAN,
            brightness: f32::INFINITY,
            contrast: -5.0,
            saturation: 99.0,
            vibrance: f32::NEG_INFINITY,
            temperature: 12.0,
            tint: f32::NAN,
            shadows: -9.0,
            midtones: f32::NAN,
            highlights: 9.0,
            lift: [f32::NAN, 2.0, -2.0],
            gamma: [f32::INFINITY; 3],
            gain: [-1.5, 0.25, f32::NAN],
            levels: Levels {
                black_in: f32::NAN,
                white_in: 0.0,
                gamma: 0.0,
                black_out: 5.0,
                white_out: -5.0,
            },
        }
        .sanitized();
        assert_eq!(grade.exposure, 0.0);
        // +∞ is not a usable number, so it falls back to the neutral value.
        assert_eq!(grade.brightness, 0.0);
        assert_eq!(grade.contrast, 0.0);
        assert_eq!(grade.saturation, 3.0);
        assert_eq!(grade.vibrance, 0.0);
        assert_eq!(grade.temperature, 1.0);
        assert_eq!(grade.tint, 0.0);
        assert_eq!(grade.shadows, -1.0);
        assert_eq!(grade.highlights, 1.0);
        assert_eq!(grade.lift, [0.0, 1.0, -1.0]);
        assert_eq!(grade.gamma, [0.0, 0.0, 0.0]);
        assert_eq!(grade.gain, [-1.0, 0.25, 0.0]);
        assert!(grade.levels.white_in > grade.levels.black_in);
        assert!(grade.levels.black_out < grade.levels.white_out);
        let pixel = grade.apply([0.3, 0.6, 0.9]);
        assert!(pixel.iter().all(|value| value.is_finite()));
    }

    #[test]
    fn levels_stretch_and_preserve_black_and_white() {
        let levels = Levels {
            black_in: 0.2,
            white_in: 0.8,
            gamma: 1.0,
            black_out: 0.0,
            white_out: 1.0,
        }
        .sanitized();
        assert!((levels.map(0.2) - 0.0).abs() < 1e-6);
        assert!((levels.map(0.8) - 1.0).abs() < 1e-6);
        assert!((levels.map(0.5) - 0.5).abs() < 1e-6);
        assert_eq!(levels.map(0.0), 0.0);
        let mut grade = Grade::neutral();
        grade.levels = levels;
        for (result, expected) in grade
            .apply([0.0, 0.5, 1.0])
            .into_iter()
            .zip([0.0f32, 0.5, 1.0])
        {
            assert!((result - expected).abs() < 1e-5, "{result} != {expected}");
        }
    }

    #[test]
    fn vibrance_keeps_grey_untouched_and_boosts_weak_colour() {
        let mut grade = Grade::neutral();
        grade.vibrance = 1.0;
        for channel in grade.apply([0.5, 0.5, 0.5]) {
            assert!((channel - 0.5).abs() < 1e-6);
        }
        let boosted = grade.apply([0.50, 0.50, 0.55]);
        assert!(boosted[2] - boosted[0] > 0.05);
        let strongly_coloured = grade.apply([0.1, 0.5, 0.9]);
        let plain = Grade::neutral();
        let reference = plain.apply([0.1, 0.5, 0.9]);
        let weak_ratio = (boosted[2] - boosted[0]) / (0.55 - 0.50);
        let strong_ratio = (strongly_coloured[2] - strongly_coloured[0])
            / (reference[2] - reference[0]);
        assert!(weak_ratio > 1.5, "{weak_ratio}");
        assert!(strong_ratio > 1.0 && strong_ratio < weak_ratio, "{strong_ratio}");
    }

    #[test]
    fn strength_blend_moves_towards_neutral() {
        let mut target = Grade::neutral();
        target.contrast = 1.8;
        target.temperature = 0.4;
        target.levels.black_in = 0.2;
        assert_eq!(blend_neutral_to(&target, 0.0), Grade::neutral().sanitized());
        assert_eq!(blend_neutral_to(&target, 1.0), target.sanitized());
        let half = blend_neutral_to(&target, 0.5);
        assert!((half.contrast - 1.4).abs() < 1e-5);
        assert!((half.temperature - 0.2).abs() < 1e-5);
        assert!((half.levels.black_in - 0.1).abs() < 1e-5);
    }

    #[test]
    fn channel_conversion_rounds_and_guards() {
        assert_eq!(channel_to_u8(0.0), 0);
        assert_eq!(channel_to_u8(1.0), 255);
        assert_eq!(channel_to_u8(0.5), 128);
        assert_eq!(channel_to_u8(f32::NAN), 0);
        assert_eq!(channel_to_u8(4.0), 255);
        assert_eq!(channel_to_u8(-4.0), 0);
    }
}
