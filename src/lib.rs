pub mod library;
pub mod lut;
pub mod png;

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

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
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_preserves_alpha_and_pixels() {
        let image = Image {
            width: 2,
            height: 1,
            rgba: vec![0, 127, 255, 17, 255, 20, 0, 255],
        };
        assert_eq!(image.adjusted(Adjustments::default(), None), image);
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
    }
}
