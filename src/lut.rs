use std::path::Path;

#[derive(Clone, Debug)]
pub struct Lut {
    pub title: String,
    pub size: usize,
    pub is_3d: bool,
    min: [f32; 3],
    max: [f32; 3],
    values: Vec<[f32; 3]>,
}
impl Lut {
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let metadata =
            std::fs::metadata(path).map_err(|e| format!("Не удалось открыть LUT: {e}"))?;
        if metadata.len() > 32_000_000 {
            return Err("LUT больше 32 МБ".into());
        }
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("LUT должен быть UTF-8: {e}"))?;
        Self::parse(&text)
    }
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut title = String::new();
        let mut size = 0usize;
        let mut is_3d = false;
        let mut min = [0., 0., 0.];
        let mut max = [1., 1., 1.];
        let mut values = Vec::new();
        let mut have_min = false;
        let mut have_max = false;
        for (line_no, raw) in text.lines().enumerate() {
            let mut quoted = false;
            let end = raw
                .char_indices()
                .find_map(|(i, ch)| match ch {
                    '"' => {
                        quoted = !quoted;
                        None
                    }
                    '#' if !quoted => Some(i),
                    _ => None,
                })
                .unwrap_or(raw.len());
            let line = raw[..end].trim();
            if line.is_empty() {
                continue;
            }
            let mut fields = line.split_whitespace();
            let head = fields.next().unwrap();
            let fail = || format!("Ошибка LUT, строка {}: {}", line_no + 1, line);
            match head {
                "TITLE" => {
                    if !values.is_empty() {
                        return Err(fail());
                    }
                    let v = line[5..].trim();
                    if !v.starts_with('"') || !v.ends_with('"') || v.len() < 2 || v.len() > 258 {
                        return Err(fail());
                    }
                    title = v[1..v.len() - 1].to_string();
                }
                "LUT_1D_SIZE" | "LUT_3D_SIZE" => {
                    if size != 0 || !values.is_empty() {
                        return Err(
                            "Поддерживается одна таблица 1D или 3D, без комбинированных LUT".into(),
                        );
                    }
                    size = fields
                        .next()
                        .ok_or_else(fail)?
                        .parse()
                        .map_err(|_| fail())?;
                    is_3d = head == "LUT_3D_SIZE";
                    let max_size = if is_3d { 65 } else { 65536 };
                    if fields.next().is_some() || size < 2 || size > max_size {
                        return Err(format!("Размер LUT должен быть от 2 до {max_size}"));
                    }
                }
                "DOMAIN_MIN" | "DOMAIN_MAX" => {
                    if !values.is_empty()
                        || (head == "DOMAIN_MIN" && have_min)
                        || (head == "DOMAIN_MAX" && have_max)
                    {
                        return Err(fail());
                    }
                    let v = parse_triplet(fields.collect(), line_no)?;
                    if head == "DOMAIN_MIN" {
                        min = v;
                        have_min = true;
                    } else {
                        max = v;
                        have_max = true;
                    }
                }
                _ => {
                    if size == 0 {
                        return Err(format!("Неизвестная директива или нет размера LUT: {head}"));
                    }
                    let mut nums = vec![head];
                    nums.extend(fields);
                    let expected = if is_3d { size * size * size } else { size };
                    if values.len() >= expected {
                        return Err("В LUT больше строк, чем указано размером".into());
                    }
                    values.push(parse_triplet(nums, line_no)?);
                }
            }
        }
        if size == 0 {
            return Err("В LUT отсутствует LUT_1D_SIZE или LUT_3D_SIZE".into());
        }
        if (0..3).any(|i| min[i] >= max[i]) {
            return Err("DOMAIN_MIN должен быть меньше DOMAIN_MAX".into());
        }
        let expected = if is_3d { size * size * size } else { size };
        if values.len() != expected {
            return Err(format!(
                "Неверное число строк LUT: {}, ожидалось {expected}",
                values.len()
            ));
        }
        Ok(Self {
            title,
            size,
            is_3d,
            min,
            max,
            values,
        })
    }
    pub fn sample(&self, input: [f32; 3]) -> [f32; 3] {
        let n = (self.size - 1) as f32;
        let pos = std::array::from_fn::<f32, 3, _>(|i| {
            ((input[i] - self.min[i]) / (self.max[i] - self.min[i])).clamp(0., 1.) * n
        });
        let lo = pos.map(|v| v.floor() as usize);
        let hi = lo.map(|x| (x + 1).min(self.size - 1));
        let t = std::array::from_fn::<f32, 3, _>(|i| pos[i] - lo[i] as f32);
        if !self.is_3d {
            return std::array::from_fn(|i| {
                self.values[lo[i]][i] * (1. - t[i]) + self.values[hi[i]][i] * t[i]
            });
        }
        let mut out = [0.; 3];
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    let ri = if r == 0 { lo[0] } else { hi[0] };
                    let gi = if g == 0 { lo[1] } else { hi[1] };
                    let bi = if b == 0 { lo[2] } else { hi[2] };
                    let weight = (if r == 0 { 1. - t[0] } else { t[0] })
                        * (if g == 0 { 1. - t[1] } else { t[1] })
                        * (if b == 0 { 1. - t[2] } else { t[2] });
                    let value = self.values[ri + gi * self.size + bi * self.size * self.size];
                    for i in 0..3 {
                        out[i] += value[i] * weight;
                    }
                }
            }
        }
        out
    }
}
fn parse_triplet(fields: Vec<&str>, line: usize) -> Result<[f32; 3], String> {
    if fields.len() != 3 {
        return Err(format!("Строка {}: ожидаются три числа", line + 1));
    }
    let mut out = [0.; 3];
    for i in 0..3 {
        out[i] = fields[i]
            .parse::<f32>()
            .map_err(|_| format!("Строка {}: неверное число", line + 1))?;
        if !out[i].is_finite() || out[i].abs() > 1_000_000.0 {
            return Err(format!(
                "Строка {}: число вне допустимого диапазона",
                line + 1
            ));
        }
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_cube_interpolates_rgb_fastest() {
        let c="TITLE \"identity\"\nLUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        let lut = Lut::parse(c).unwrap();
        let p = lut.sample([0.25, 0.75, 0.5]);
        for (x, y) in p.into_iter().zip([0.25, 0.75, 0.5]) {
            assert!((x - y).abs() < 1e-6);
        }
    }
    #[test]
    fn title_hash_and_comments() {
        let lut = Lut::parse("TITLE \"look #1\" # comment\nLUT_1D_SIZE 2\n0 0 0 # black\n1 1 1\n")
            .unwrap();
        assert_eq!(lut.title, "look #1");
    }
    #[test]
    fn one_d_and_domains() {
        let lut = Lut::parse("LUT_1D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2\n1 1 1\n0 0 0\n")
            .unwrap();
        assert_eq!(lut.sample([0., 1., 2.]), [1., 0.5, 0.]);
    }
    #[test]
    fn rejects_bad_data() {
        for s in [
            "LUT_3D_SIZE 2\n0 0 0",
            "LUT_1D_SIZE 2\nNaN 0 0\n1 1 1",
            "LUT_1D_SIZE 2\nLUT_3D_SIZE 2",
            "LUT_3D_SIZE 10000",
        ] {
            assert!(Lut::parse(s).is_err());
        }
    }
}
