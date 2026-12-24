pub mod autocolor;
pub mod grade;
pub mod history;
pub mod json;
pub mod library;
pub mod lut;
pub mod nexora;
pub mod png;
pub mod preset;

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The four sliders of the first release, kept so v0.1 code and presets still work.
#[derive(Clone, Copy, Debug)]
pub struct Adjustments {
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub intensity: f32,
}
impl Default for Adjustments {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            intensity: 1.0,
        }
    }
}
impl Adjustments {
    /// Converts the legacy bipolar sliders into the current grade model.
    ///
    /// `adjusted()` saturates before it applies contrast/brightness, while the current
    /// pipeline applies contrast/brightness first; with only one of the two sliders in
    /// use the results are identical, and presets are migrated with that caveat.
    pub fn to_grade(&self) -> grade::Grade {
        let mut target = grade::Grade::neutral();
        target.brightness = grade::clamp_finite(self.brightness, -1.0, 1.0, 0.0);
        target.contrast = grade::clamp_finite(1.0 + self.contrast, 0.0, 3.0, 1.0);
        target.saturation = grade::clamp_finite(1.0 + self.saturation, 0.0, 3.0, 1.0);
        target.sanitized()
    }

    /// LUT strength clamped into `0..=1`, with NaN behaving as "no LUT".
    pub fn lut_mix(&self) -> f32 {
        grade::clamp_finite(self.intensity, 0.0, 1.0, 0.0)
    }
}
impl Image {
    pub fn validate(&self) -> Result<(), String> {
        let len = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or("Слишком большое изображение")?;
        if self.width == 0
            || self.height == 0
            || self.width > 16384
            || self.height > 16384
            || len > 160_000_000
            || len != self.rgba.len()
        {
            return Err("Неверный размер изображения или превышен предел 40 Мп".into());
        }
        Ok(())
    }
    pub fn preview(&self, limit: u32) -> Self {
        let largest = self.width.max(self.height);
        if largest <= limit {
            return self.clone();
        }
        let w = ((self.width as u64 * limit as u64 / largest as u64) as u32).max(1);
        let h = ((self.height as u64 * limit as u64 / largest as u64) as u32).max(1);
        let mut pixels = vec![0; w as usize * h as usize * 4];
        for y in 0..h {
            for x in 0..w {
                let sx = x as u64 * self.width as u64 / w as u64;
                let sy = y as u64 * self.height as u64 / h as u64;
                let src = (sy as usize * self.width as usize + sx as usize) * 4;
                let dst = (y as usize * w as usize + x as usize) * 4;
                pixels[dst..dst + 4].copy_from_slice(&self.rgba[src..src + 4]);
            }
        }
        Self {
            width: w,
            height: h,
            rgba: pixels,
        }
    }

    /// Legacy v0.1 pipeline: LUT, then saturation, then contrast and brightness.
    ///
    /// Kept unchanged so existing presets, tests and exported files stay reproducible.
    /// New code should call [`Image::graded`].
    pub fn adjusted(&self, a: Adjustments, lut: Option<&lut::Lut>) -> Self {
        let mut out = self.clone();
        let brightness = a.brightness.clamp(-1.0, 1.0);
        let contrast = (1.0 + a.contrast.clamp(-1.0, 1.0)).max(0.0);
        let saturation = (1.0 + a.saturation.clamp(-1.0, 1.0)).max(0.0);
        let mix = a.intensity.clamp(0.0, 1.0);
        for p in out.rgba.chunks_exact_mut(4) {
            let original = [p[0] as f32 / 255., p[1] as f32 / 255., p[2] as f32 / 255.];
            let mapped = lut.map(|l| l.sample(original)).unwrap_or(original);
            let mut rgb = [0.0; 3];
            for i in 0..3 {
                rgb[i] = original[i] + (mapped[i] - original[i]) * mix;
            }
            let luma = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
            for i in 0..3 {
                let color = luma + (rgb[i] - luma) * saturation;
                p[i] = (((color - 0.5) * contrast + 0.5 + brightness).clamp(0.0, 1.0) * 255.0)
                    .round() as u8;
            }
        }
        out
    }

    /// Current pipeline: validated grade + optional LUT, alpha untouched.
    ///
    /// The grade and the LUT mix are sanitized first, so a NaN slider or a hostile
    /// preset can never reach the pixel loop. The image itself must be valid, otherwise
    /// an error is returned instead of a silently wrong result.
    pub fn graded(
        &self,
        grade: &grade::Grade,
        lut: Option<&lut::Lut>,
        lut_mix: f32,
    ) -> Result<Self, String> {
        self.validate()?;
        let grade = grade.sanitized();
        let mix = grade::clamp_finite(lut_mix, 0.0, 1.0, 0.0);
        let active_lut = if mix > 0.0 { lut } else { None };
        let mut out = self.clone();
        for pixel in out.rgba.chunks_exact_mut(4) {
            let original = [
                pixel[0] as f32 / 255.0,
                pixel[1] as f32 / 255.0,
                pixel[2] as f32 / 255.0,
            ];
            let source = match active_lut {
                None => original,
                Some(table) => {
                    let mapped = table.sample(original);
                    if mix >= 1.0 {
                        mapped
                    } else {
                        [
                            grade::lerp(original[0], mapped[0], mix),
                            grade::lerp(original[1], mapped[1], mix),
                            grade::lerp(original[2], mapped[2], mix),
                        ]
                    }
                }
            };
            let result = grade.apply(source);
            pixel[0] = grade::channel_to_u8(result[0]);
            pixel[1] = grade::channel_to_u8(result[1]);
            pixel[2] = grade::channel_to_u8(result[2]);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grade::Grade;

    fn sample_image() -> Image {
        Image {
            width: 2,
            height: 1,
            rgba: vec![0, 127, 255, 17, 255, 20, 0, 255],
        }
    }

    #[test]
    fn identity_preserves_alpha_and_pixels() {
        let image = sample_image();
        assert_eq!(image.adjusted(Adjustments::default(), None), image);
        assert_eq!(
            image.graded(&Grade::neutral(), None, 1.0).unwrap(),
            image
        );
    }
    #[test]
    fn adjustments_and_preview_are_real() {
        let image = Image {
            width: 2,
            height: 1,
            rgba: vec![50, 100, 150, 64, 200, 100, 0, 255],
        };
        let a = Adjustments {
            brightness: 0.2,
            ..Adjustments::default()
        };
        assert_eq!(image.adjusted(a, None).rgba[0], 101);
        assert_eq!(image.preview(1).width, 1);
        assert_eq!(image.adjusted(a, None).rgba[3], 64);
        // The legacy sliders and the grade model agree for a single active slider.
        let graded = image.graded(&a.to_grade(), None, a.lut_mix()).unwrap();
        assert_eq!(graded.rgba, image.adjusted(a, None).rgba);
    }

    #[test]
    fn graded_matches_legacy_adjusted_for_the_old_sliders() {
        let image = Image {
            width: 3,
            height: 1,
            rgba: vec![10, 200, 90, 255, 0, 0, 0, 128, 255, 255, 255, 0],
        };
        for (brightness, contrast, saturation) in [
            (0.2f32, 0.0f32, 0.0f32),
            (0.0, 0.4, 0.0),
            (0.0, 0.0, -0.5),
            (-0.3, 0.0, 0.0),
        ] {
            let adjustments = Adjustments {
                brightness,
                contrast,
                saturation,
                intensity: 1.0,
            };
            assert_eq!(
                image.graded(&adjustments.to_grade(), None, 1.0).unwrap(),
                image.adjusted(adjustments, None),
                "{brightness} {contrast} {saturation}"
            );
        }
    }

    #[test]
    fn graded_rejects_invalid_images() {
        let broken = Image {
            width: 4,
            height: 4,
            rgba: vec![0; 8],
        };
        assert!(broken.graded(&Grade::neutral(), None, 1.0).is_err());
        let empty = Image {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        };
        assert!(empty.graded(&Grade::neutral(), None, 1.0).is_err());
    }

    #[test]
    fn graded_sanitizes_hostile_values() {
        let image = sample_image();
        let hostile = Grade {
            contrast: f32::NAN,
            brightness: f32::INFINITY,
            saturation: -4.0,
            exposure: f32::NAN,
            ..Grade::neutral()
        };
        let result = image.graded(&hostile, None, f32::NAN).unwrap();
        assert_eq!(result.rgba.len(), image.rgba.len());
        assert_eq!(result.rgba[3], image.rgba[3]);
        assert_eq!(result.rgba[7], image.rgba[7]);
        // saturation -4 is clamped to 0, so every pixel becomes grey but stays finite.
        let grey = &result.rgba[0..3];
        assert_eq!(grey[0], grey[1]);
    }

    #[test]
    fn lut_mix_is_bounded() {
        let image = sample_image();
        let lut = lut::Lut::parse("LUT_1D_SIZE 2\n1 1 1\n0 0 0\n").unwrap();
        let without = image.graded(&Grade::neutral(), Some(&lut), 0.0).unwrap();
        assert_eq!(without, image);
        let full = image.graded(&Grade::neutral(), Some(&lut), 1.0).unwrap();
        assert_eq!(&full.rgba[..4], &[255, 128, 0, 17]);
        let clamped = image
            .graded(&Grade::neutral(), Some(&lut), 42.0)
            .unwrap();
        assert_eq!(clamped, full);
        let nan = image
            .graded(&Grade::neutral(), Some(&lut), f32::NAN)
            .unwrap();
        assert_eq!(nan, image);
    }

    #[test]
    fn adjustments_convert_into_grade_and_clamp() {
        let adjustments = Adjustments {
            brightness: 5.0,
            contrast: 10.0,
            saturation: -9.0,
            intensity: f32::NAN,
        };
        let grade = adjustments.to_grade();
        assert_eq!(grade.brightness, 1.0);
        assert_eq!(grade.contrast, 3.0);
        assert_eq!(grade.saturation, 0.0);
        assert_eq!(adjustments.lut_mix(), 0.0);
    }
}
