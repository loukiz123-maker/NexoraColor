//! Deterministic automatic colour analysis.
//!
//! The analyser never looks at every pixel of a large file: it walks the preview with a
//! fixed stride, so the same image always yields the same numbers, and a 40 MP file is
//! not slower than a 1 MP one. Everything is derived from histograms and trimmed
//! percentiles (0.5 % / 99.5 %) instead of minimum/maximum values, so a handful of dead
//! pixels or sensor hot pixels cannot drag the suggestion around.
//!
//! The suggestion is limited three times: by the mode, by the strength the caller passes
//! and by [`Grade::sanitized`], so an extreme frame can only ever produce a bounded,
//! finite grade. Auto colour deliberately uses only stages NexoraStudio can also express
//! (no levels), which keeps the "передать в NexoraStudio" round trip meaningful.

use crate::grade::{blend_neutral_to, clamp_finite, Grade, TEMPERATURE_GAIN, TINT_GAIN_G};
use crate::Image;

pub const HISTOGRAM_BINS: usize = 256;
/// Pixels sampled by default; enough for stable percentiles on a 1100 px preview.
pub const DEFAULT_SAMPLE_LIMIT: usize = 250_000;
/// Below this many opaque pixels the statistics are not trusted for a suggestion.
pub const MIN_PIXELS: u64 = 256;
/// Alpha below this value is treated as fully transparent and skipped.
const ALPHA_THRESHOLD: u8 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoMode {
    NeutralBalance,
    CinemaSoft,
    HighContrast,
}

impl AutoMode {
    pub const ALL: [AutoMode; 3] = [
        AutoMode::NeutralBalance,
        AutoMode::CinemaSoft,
        AutoMode::HighContrast,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AutoMode::NeutralBalance => "Авто: нейтральный баланс",
            AutoMode::CinemaSoft => "Авто: кино (мягко)",
            AutoMode::HighContrast => "Авто: высокий контраст",
        }
    }

    /// Stable identifier used in logs and presets.
    pub fn key(self) -> &'static str {
        match self {
            AutoMode::NeutralBalance => "neutral_balance",
            AutoMode::CinemaSoft => "cinema_soft",
            AutoMode::HighContrast => "high_contrast",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "neutral_balance" => Some(AutoMode::NeutralBalance),
            "cinema_soft" => Some(AutoMode::CinemaSoft),
            "high_contrast" => Some(AutoMode::HighContrast),
            _ => None,
        }
    }
}

/// Histogram-based description of a frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    /// Number of opaque pixels that were sampled.
    pub pixels: u64,
    pub luma_histogram: [u64; HISTOGRAM_BINS],
    pub channel_histogram: [[u64; HISTOGRAM_BINS]; 3],
    /// 0.5 % percentile of luma.
    pub black_point: f32,
    /// 99.5 % percentile of luma.
    pub white_point: f32,
    pub median: f32,
    pub mean: f32,
    /// Share of pixels in the darkest two bins.
    pub black_clipping: f32,
    /// Share of pixels in the brightest two bins.
    pub white_clipping: f32,
    /// Mean max-minus-min of the colour channels.
    pub mean_chroma: f32,
}

impl Analysis {
    fn empty() -> Self {
        Self {
            pixels: 0,
            luma_histogram: [0; HISTOGRAM_BINS],
            channel_histogram: [[0; HISTOGRAM_BINS]; 3],
            black_point: 0.0,
            white_point: 0.0,
            median: 0.0,
            mean: 0.0,
            black_clipping: 0.0,
            white_clipping: 0.0,
            mean_chroma: 0.0,
        }
    }

    /// Frame without usable detail: everything is (almost) black.
    pub fn is_black_frame(&self) -> bool {
        self.white_point <= 0.004 && self.median <= 0.004
    }

    /// Frame without usable detail: everything is (almost) white.
    pub fn is_white_frame(&self) -> bool {
        self.black_point >= 0.996
    }

    pub fn spread(&self) -> f32 {
        (self.white_point - self.black_point).max(0.0)
    }

    fn percentile_of(histogram: &[u64; HISTOGRAM_BINS], total: u64, fraction: f32) -> f32 {
        if total == 0 {
            return 0.0;
        }
        let fraction = clamp_finite(fraction, 0.0, 1.0, 0.0);
        let target = ((fraction as f64) * (total as f64)).round();
        let target = if target < 1.0 { 1 } else { target as u64 };
        let mut seen = 0u64;
        for (bin, count) in histogram.iter().enumerate() {
            seen += *count;
            if seen >= target {
                return bin as f32 / (HISTOGRAM_BINS - 1) as f32;
            }
        }
        1.0
    }

    pub fn luma_percentile(&self, fraction: f32) -> f32 {
        Self::percentile_of(&self.luma_histogram, self.pixels, fraction)
    }

    pub fn channel_percentile(&self, channel: usize, fraction: f32) -> f32 {
        if channel >= 3 {
            return 0.0;
        }
        Self::percentile_of(&self.channel_histogram[channel], self.pixels, fraction)
    }
}

/// Integer BT.709 luma bucket; integer math keeps the histogram identical on every run.
#[inline]
fn luma_bin(red: u8, green: u8, blue: u8) -> usize {
    let value = 2126 * red as u32 + 7152 * green as u32 + 722 * blue as u32;
    ((value + 5_000) / 10_000).min(255) as usize
}

/// Analyses `image`, sampling at most `sample_limit` pixels.
pub fn analyze(image: &Image, sample_limit: usize) -> Result<Analysis, String> {
    image.validate()?;
    let total_pixels = image.width as usize * image.height as usize;
    if total_pixels == 0 {
        return Err("Пустое изображение: анализировать нечего".to_owned());
    }
    let limit = sample_limit.clamp(1_024, 4_000_000);
    let mut step = (total_pixels / limit).max(1);
    if step > 1 && step % 2 == 0 {
        // An odd stride cannot land on one column of a regular pattern only.
        step += 1;
    }
    let mut analysis = Analysis::empty();
    let mut chroma_sum = 0f64;
    let mut index = 0usize;
    while index < total_pixels {
        let offset = index * 4;
        let red = image.rgba[offset];
        let green = image.rgba[offset + 1];
        let blue = image.rgba[offset + 2];
        let alpha = image.rgba[offset + 3];
        if alpha >= ALPHA_THRESHOLD {
            analysis.luma_histogram[luma_bin(red, green, blue)] += 1;
            analysis.channel_histogram[0][red as usize] += 1;
            analysis.channel_histogram[1][green as usize] += 1;
            analysis.channel_histogram[2][blue as usize] += 1;
            let high = red.max(green).max(blue) as f64;
            let low = red.min(green).min(blue) as f64;
            chroma_sum += (high - low) / 255.0;
            analysis.pixels += 1;
        }
        index += step;
    }
    if analysis.pixels == 0 {
        return Err("Все пиксели прозрачные: анализ невозможен".to_owned());
    }
    let total = analysis.pixels;
    analysis.black_point = analysis.luma_percentile(0.005);
    analysis.white_point = analysis.luma_percentile(0.995);
    analysis.median = analysis.luma_percentile(0.5);
    let weighted: u64 = analysis
        .luma_histogram
        .iter()
        .enumerate()
        .map(|(bin, count)| bin as u64 * *count)
        .sum();
    analysis.mean = (weighted as f64 / total as f64 / (HISTOGRAM_BINS - 1) as f64) as f32;
    analysis.black_clipping =
        ((analysis.luma_histogram[0] + analysis.luma_histogram[1]) as f64 / total as f64) as f32;
    analysis.white_clipping = ((analysis.luma_histogram[HISTOGRAM_BINS - 1]
        + analysis.luma_histogram[HISTOGRAM_BINS - 2]) as f64
        / total as f64) as f32;
    analysis.mean_chroma = (chroma_sum / total as f64) as f32;
    Ok(analysis)
}

/// The outcome of an automatic pass: a bounded grade plus what the user should know.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub mode: AutoMode,
    pub grade: Grade,
    pub notes: Vec<String>,
    /// 0.0 when the frame gave the analysis nothing to work with.
    pub confidence: f32,
}

struct ModeShape {
    target_spread: f32,
    contrast_gain: f32,
    contrast_cap: f32,
    target_luma: f32,
    saturation: f32,
    vibrance: f32,
    shadow_lift: f32,
    highlight_roll: f32,
    exposure_limit: f32,
}

fn mode_shape(mode: AutoMode) -> ModeShape {
    match mode {
        AutoMode::NeutralBalance => ModeShape {
            target_spread: 0.78,
            contrast_gain: 1.6,
            contrast_cap: 1.45,
            target_luma: 0.50,
            saturation: 1.0,
            vibrance: 0.0,
            shadow_lift: 0.0,
            highlight_roll: 0.0,
            exposure_limit: 0.7,
        },
        AutoMode::CinemaSoft => ModeShape {
            target_spread: 0.72,
            contrast_gain: 1.2,
            contrast_cap: 1.18,
            target_luma: 0.48,
            saturation: 0.97,
            vibrance: 0.0,
            shadow_lift: 0.03,
            highlight_roll: -0.01,
            exposure_limit: 0.6,
        },
        AutoMode::HighContrast => ModeShape {
            target_spread: 0.90,
            contrast_gain: 2.4,
            contrast_cap: 1.85,
            target_luma: 0.50,
            saturation: 1.05,
            vibrance: 0.05,
            shadow_lift: -0.02,
            highlight_roll: 0.02,
            exposure_limit: 0.8,
        },
    }
}

/// Rounds a grade to four decimals so identical frames produce byte-identical presets.
pub fn quantize_grade(grade: &Grade) -> Grade {
    fn quantize(value: f32) -> f32 {
        if !value.is_finite() {
            return 0.0;
        }
        let rounded = (value * 10_000.0).round() / 10_000.0;
        if rounded == 0.0 {
            0.0
        } else {
            rounded
        }
    }
    let mut result = *grade;
    result.exposure = quantize(grade.exposure);
    result.brightness = quantize(grade.brightness);
    result.contrast = quantize(grade.contrast);
    result.saturation = quantize(grade.saturation);
    result.vibrance = quantize(grade.vibrance);
    result.temperature = quantize(grade.temperature);
    result.tint = quantize(grade.tint);
    result.shadows = quantize(grade.shadows);
    result.midtones = quantize(grade.midtones);
    result.highlights = quantize(grade.highlights);
    result.lift = grade.lift.map(quantize);
    result.gamma = grade.gamma.map(quantize);
    result.gain = grade.gain.map(quantize);
    result.levels = crate::grade::Levels {
        black_in: quantize(grade.levels.black_in),
        white_in: quantize(grade.levels.white_in),
        gamma: quantize(grade.levels.gamma),
        black_out: quantize(grade.levels.black_out),
        white_out: quantize(grade.levels.white_out),
    };
    result
}

/// Builds a strength-limited suggestion from an analysis.
pub fn suggest(analysis: &Analysis, mode: AutoMode, strength: f32) -> Suggestion {
    let strength = clamp_finite(strength, 0.0, 1.0, 0.0);
    let mut notes = Vec::new();
    if analysis.pixels < MIN_PIXELS {
        notes.push("Мало пикселей для анализа: результат осторожный.".to_owned());
    }
    if analysis.is_black_frame() {
        notes.push("Кадр почти чёрный: автоцвет не применяется, чтобы не вытянуть шум.".to_owned());
        return Suggestion {
            mode,
            grade: Grade::neutral(),
            notes,
            confidence: 0.0,
        };
    }
    if analysis.is_white_frame() {
        notes.push("Кадр почти белый: автоцвет не применяется.".to_owned());
        return Suggestion {
            mode,
            grade: Grade::neutral(),
            notes,
            confidence: 0.0,
        };
    }
    let shape = mode_shape(mode);
    let mut target = Grade::neutral();

    let spread = analysis.spread();
    let deficit = (shape.target_spread - spread).max(0.0);
    target.contrast = (1.0 + deficit * shape.contrast_gain).min(shape.contrast_cap);

    let mut exposure = ((shape.target_luma + 0.02) / (analysis.median + 0.02))
        .log2()
        .clamp(-shape.exposure_limit, shape.exposure_limit);
    if analysis.white_clipping > 0.02 && exposure > 0.0 {
        exposure = 0.0;
        notes.push("Света уже в клиппинге: экспозиция не повышается.".to_owned());
    }
    if analysis.black_clipping > 0.05 && exposure < 0.0 {
        exposure = 0.0;
        notes.push("Тени уже в клиппинге: экспозиция не понижается.".to_owned());
    }
    target.exposure = exposure;

    let red = analysis.channel_percentile(0, 0.5);
    let green = analysis.channel_percentile(1, 0.5);
    let blue = analysis.channel_percentile(2, 0.5);
    let average = (red + green + blue) / 3.0;
    if average > 0.02 {
        let red_gain = (average / red.max(0.01)).clamp(0.5, 2.0);
        let green_gain = (average / green.max(0.01)).clamp(0.5, 2.0);
        let blue_gain = (average / blue.max(0.01)).clamp(0.5, 2.0);
        target.temperature =
            ((red_gain - blue_gain) / (2.0 * TEMPERATURE_GAIN)).clamp(-0.5, 0.5);
        target.tint = ((1.0 - green_gain) / TINT_GAIN_G).clamp(-0.4, 0.4);
        if target.temperature.abs() > 0.05 || target.tint.abs() > 0.05 {
            notes.push("Обнаружен цветовой сдвиг: баланс белого скорректирован.".to_owned());
        }
    }

    target.saturation = shape.saturation;
    if analysis.mean_chroma < 0.06 {
        // A nearly monochrome frame must not be pushed into colour noise.
        target.saturation = target.saturation.min(1.0);
    }
    target.vibrance = shape.vibrance;
    target.shadows = shape.shadow_lift;
    target.highlights = shape.highlight_roll;
    if spread < 0.35 {
        notes.push("Низкий контраст кадра: контраст повышен.".to_owned());
    }
    if analysis.white_clipping > 0.02 {
        notes.push("Есть пересветы: следите за светами вручную.".to_owned());
    }
    if analysis.black_clipping > 0.05 {
        notes.push("Есть провалы в тенях: деталь не восстанавливается.".to_owned());
    }

    let grade = quantize_grade(&blend_neutral_to(&target, strength)).sanitized();
    let coverage = (analysis.pixels as f64 / MIN_PIXELS as f64).min(1.0) as f32;
    let confidence = (0.4 + 0.6 * coverage) * (0.5 + 0.5 * spread.min(1.0));
    Suggestion {
        mode,
        grade,
        notes,
        confidence,
    }
}

/// Convenience wrapper used by the UI: analyse with the default sample limit and suggest.
pub fn auto_grade(image: &Image, mode: AutoMode, strength: f32) -> Result<Suggestion, String> {
    let analysis = analyze(image, DEFAULT_SAMPLE_LIMIT)?;
    Ok(suggest(&analysis, mode, strength))
}

/// Mean luma of a grade applied to mid grey; used by tests and by the UI status line.
pub fn mid_grey_after(grade: &Grade) -> [u8; 3] {
    let middle = grade.sanitized().apply([0.5, 0.5, 0.5]);
    middle.map(crate::grade::channel_to_u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image_from(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Image {
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&pixel(x, y));
            }
        }
        Image {
            width,
            height,
            rgba,
        }
    }

    fn gradient() -> Image {
        image_from(64, 48, |x, y| {
            let value = ((x * 4 + y) % 256) as u8;
            [value, value.saturating_add(10), value.saturating_sub(5), 255]
        })
    }

    #[test]
    fn black_frame_produces_neutral_grade_with_note() {
        let image = image_from(32, 32, |_, _| [0, 0, 0, 255]);
        let analysis = analyze(&image, DEFAULT_SAMPLE_LIMIT).unwrap();
        assert!(analysis.is_black_frame());
        assert_eq!(analysis.pixels, 1024);
        for mode in AutoMode::ALL {
            let suggestion = suggest(&analysis, mode, 1.0);
            assert_eq!(suggestion.grade, Grade::neutral().sanitized());
            assert!(suggestion.notes.iter().any(|note| note.contains("чёрный")));
            assert_eq!(suggestion.confidence, 0.0);
        }
    }

    #[test]
    fn white_frame_stays_bounded_and_finite() {
        let image = image_from(32, 32, |_, _| [255, 255, 255, 255]);
        let analysis = analyze(&image, DEFAULT_SAMPLE_LIMIT).unwrap();
        assert!(analysis.is_white_frame());
        for mode in AutoMode::ALL {
            let suggestion = suggest(&analysis, mode, 1.0);
            let grade = suggestion.grade;
            assert_eq!(grade, grade.sanitized());
            assert!(grade.exposure.abs() <= 0.8);
            assert!(grade.contrast >= 1.0 && grade.contrast <= 3.0);
            let pixel = grade.apply([0.5, 0.5, 0.5]);
            assert!(pixel.iter().all(|value| value.is_finite()));
        }
    }

    #[test]
    fn transparent_only_image_is_rejected() {
        let image = image_from(8, 8, |_, _| [10, 20, 30, 0]);
        assert!(analyze(&image, DEFAULT_SAMPLE_LIMIT).is_err());
    }

    #[test]
    fn invalid_image_is_rejected() {
        let broken = Image {
            width: 4,
            height: 4,
            rgba: vec![0; 8],
        };
        assert!(analyze(&broken, DEFAULT_SAMPLE_LIMIT).is_err());
        let empty = Image {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        };
        assert!(analyze(&empty, DEFAULT_SAMPLE_LIMIT).is_err());
    }

    #[test]
    fn analysis_is_deterministic_and_ignores_rare_outliers() {
        let image = gradient();
        let first = analyze(&image, DEFAULT_SAMPLE_LIMIT).unwrap();
        let second = analyze(&image, DEFAULT_SAMPLE_LIMIT).unwrap();
        assert_eq!(first, second);

        // Sprinkling a few percent of pure white pixels must not move the white point.
        let mut noisy = image.clone();
        for index in (0..noisy.rgba.len() / 4).step_by(997) {
            noisy.rgba[index * 4] = 255;
            noisy.rgba[index * 4 + 1] = 255;
            noisy.rgba[index * 4 + 2] = 255;
        }
        let outlier = analyze(&noisy, DEFAULT_SAMPLE_LIMIT).unwrap();
        assert!((outlier.white_point - first.white_point).abs() <= 0.02);
    }

    #[test]
    fn suggestions_are_stable_under_noise_and_bounded() {
        let clean = gradient();
        let mut noisy = clean.clone();
        let mut state = 0x1234_5678u32;
        for byte in noisy.rgba.chunks_exact_mut(4) {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let jitter = ((state >> 16) % 5) as i16 - 2;
            for channel in 0..3 {
                let base = byte[channel] as i16 + jitter;
                byte[channel] = base.clamp(0, 255) as u8;
            }
        }
        let clean_analysis = analyze(&clean, DEFAULT_SAMPLE_LIMIT).unwrap();
        let noisy_analysis = analyze(&noisy, DEFAULT_SAMPLE_LIMIT).unwrap();
        for mode in AutoMode::ALL {
            let a = suggest(&clean_analysis, mode, 1.0);
            let b = suggest(&noisy_analysis, mode, 1.0);
            // Percentile statistics keep ±2 LSB of sensor-style noise from moving the result.
            assert!((a.grade.contrast - b.grade.contrast).abs() < 0.1, "{mode:?}");
            assert!((a.grade.exposure - b.grade.exposure).abs() < 0.1, "{mode:?}");
            assert!((a.grade.temperature - b.grade.temperature).abs() < 0.1, "{mode:?}");
            assert!((a.grade.tint - b.grade.tint).abs() < 0.1, "{mode:?}");
            for value in a.grade.lift.iter().chain(a.grade.gain.iter()) {
                assert_eq!(*value, 0.0);
            }
            assert_eq!(a.grade.levels, crate::grade::Levels::default());
        }
    }

    #[test]
    fn strength_limits_the_effect() {
        let analysis = analyze(&gradient(), DEFAULT_SAMPLE_LIMIT).unwrap();
        let full = suggest(&analysis, AutoMode::HighContrast, 1.0).grade;
        let off = suggest(&analysis, AutoMode::HighContrast, 0.0).grade;
        let half = suggest(&analysis, AutoMode::HighContrast, 0.5).grade;
        assert_eq!(off, Grade::neutral().sanitized());
        assert!(full.contrast > half.contrast && half.contrast > off.contrast);
        assert!(full.exposure.abs() >= half.exposure.abs());
        let nan = suggest(&analysis, AutoMode::HighContrast, f32::NAN).grade;
        assert_eq!(nan, Grade::neutral().sanitized());
    }

    #[test]
    fn flat_grey_frame_raises_contrast_without_colour_cast() {
        let image = image_from(40, 40, |_, _| [128, 128, 128, 255]);
        let analysis = analyze(&image, DEFAULT_SAMPLE_LIMIT).unwrap();
        let suggestion = suggest(&analysis, AutoMode::NeutralBalance, 1.0);
        assert!(suggestion.grade.contrast > 1.3, "{:?}", suggestion.grade);
        assert!(suggestion.grade.temperature.abs() < 1e-4);
        assert!(suggestion.grade.tint.abs() < 1e-4);
        assert!(suggestion.notes.iter().any(|note| note.contains("контраст")));
    }

    #[test]
    fn warm_frame_is_pushed_back_towards_neutral() {
        let image = image_from(40, 40, |x, _| {
            let base = 60 + (x % 120) as u8;
            [base, base / 2, base / 3, 255]
        });
        let analysis = analyze(&image, DEFAULT_SAMPLE_LIMIT).unwrap();
        let suggestion = suggest(&analysis, AutoMode::NeutralBalance, 1.0);
        assert!(suggestion.grade.temperature < -0.1, "{:?}", suggestion.grade);
        assert!(suggestion
            .notes
            .iter()
            .any(|note| note.contains("баланс белого")));
    }

    #[test]
    fn mid_grey_helper_moves_with_grade() {
        let neutral = Grade::neutral();
        assert_eq!(mid_grey_after(&neutral), [128, 128, 128]);
        let mut brighter = Grade::neutral();
        brighter.brightness = 0.2;
        assert!(mid_grey_after(&brighter)[0] > 128);
    }

    #[test]
    fn mode_keys_round_trip() {
        for mode in AutoMode::ALL {
            assert_eq!(AutoMode::from_key(mode.key()), Some(mode));
            assert!(!mode.label().is_empty());
        }
        assert_eq!(AutoMode::from_key("unknown"), None);
    }

    #[test]
    fn quantize_is_stable() {
        let mut grade = Grade::neutral();
        grade.contrast = 1.234_567_8;
        grade.temperature = -0.000_000_1;
        let quantized = quantize_grade(&grade);
        assert_eq!(quantized.contrast, 1.234_6);
        assert_eq!(quantized.temperature, 0.0);
        assert_eq!(quantize_grade(&quantized), quantized);
    }

    #[test]
    fn luma_bin_matches_bt709_weights() {
        assert_eq!(luma_bin(0, 0, 0), 0);
        assert_eq!(luma_bin(255, 255, 255), 255);
        assert_eq!(luma_bin(255, 0, 0), 54);
        assert_eq!(luma_bin(0, 255, 0), 182);
        assert_eq!(luma_bin(0, 0, 255), 18);
    }
}
