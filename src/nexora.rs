//! Bridge to the colour contract of the current NexoraStudio branch.
//!
//! Audit result (NexoraStudio `main`, commit `f679084`, package `kadrix-studio`):
//! * a clip stores `brightness`, `contrast`, `saturation`, `lift`/`gamma`/`gain`
//!   (`[f64; 3]`), `effect` (snake_case enum) and `effect_intensity`;
//! * the preview applies those fields in `media.rs::apply_grade` with BT.709 luma
//!   weights, so `lift` drives shadows, `gamma` midtones and `gain` highlights;
//! * the export/FFmpeg path builds `eq=brightness:contrast:saturation` followed by
//!   `colorbalance=rs:gs:bs:rm:gm:bm:rh:gh:bh`;
//! * there is **no** `.cube` import ("Импорт 3D LUT в формате .cube пока не
//!   поддерживается"), no preset file and no IPC interface, and the pipeline is
//!   8-bit sRGB (preview) / yuv420p (export).
//!
//! NexoraColor therefore cannot "push" a grade into a running NexoraStudio process.
//! What it can do — and what this module implements — is produce a transfer document
//! with exactly the fields, ranges and FFmpeg filter string NexoraStudio understands,
//! plus the full-fidelity NexoraColor grade for a lossless round trip.

use crate::grade::{
    self as grade_mod, clamp_finite, json_number, round6, Grade, OFFSET_LIMIT, SCALE_MAX,
    SCALE_MIN, TEMPERATURE_GAIN, TINT_GAIN_G, TINT_GAIN_RB,
};
use crate::json::Value;

/// Version of the document format produced by this module.
pub const CONTRACT_VERSION: u32 = 1;
pub const SCHEMA: &str = "nexoracolor/nexorastudio-grade";
pub const STUDIO_REPOSITORY: &str = "https://github.com/loukiz123-maker/NexoraStudio";
/// Newest branch as of this review; `main` carries the same colour contract.
pub const STUDIO_BRANCH: &str = "arena/e94b1e65-nexorastudio";
pub const STUDIO_COMMIT: &str = "4ff3eb7540eeca30033ed7243a709ee489f76ca6";
/// Project file version written by that branch; every older file down to
/// [`STUDIO_PROJECT_VERSION_MIN`] is still accepted there.
pub const STUDIO_PROJECT_VERSION: u32 = 8;
pub const STUDIO_PROJECT_VERSION_MIN: u32 = 1;
pub const STUDIO_PACKAGE: &str = "kadrix-studio";
pub const STUDIO_COLOR_SPACE: &str = "sRGB 8-bit preview, yuv420p export (no ACES/Log pipeline)";
/// Colour fields of a clip; unchanged from project v1 through v8, so one document
/// covers every NexoraStudio version from [`STUDIO_PROJECT_VERSION_MIN`] to
/// [`STUDIO_PROJECT_VERSION`].
pub const STUDIO_CLIP_FIELDS: &[&str] = &[
    "brightness",
    "contrast",
    "saturation",
    "lift",
    "gamma",
    "gain",
    "effect",
    "effect_intensity",
];

/// Mirror of NexoraStudio's `media::EffectPreset`; keys match `serde(rename_all = "snake_case")`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effect {
    #[default]
    None,
    Monochrome,
    WarmFilm,
    CoolTone,
    Vintage,
    Vignette,
    Sharpen,
    SoftFocus,
}

impl Effect {
    pub const ALL: [Effect; 8] = [
        Effect::None,
        Effect::Monochrome,
        Effect::WarmFilm,
        Effect::CoolTone,
        Effect::Vintage,
        Effect::Vignette,
        Effect::Sharpen,
        Effect::SoftFocus,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Effect::None => "none",
            Effect::Monochrome => "monochrome",
            Effect::WarmFilm => "warm_film",
            Effect::CoolTone => "cool_tone",
            Effect::Vintage => "vintage",
            Effect::Vignette => "vignette",
            Effect::Sharpen => "sharpen",
            Effect::SoftFocus => "soft_focus",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|effect| effect.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Effect::None => "Без эффекта",
            Effect::Monochrome => "Чёрно-белый",
            Effect::WarmFilm => "Тёплая плёнка",
            Effect::CoolTone => "Холодный тон",
            Effect::Vintage => "Винтаж",
            Effect::Vignette => "Виньетка",
            Effect::Sharpen => "Резкость",
            Effect::SoftFocus => "Мягкий фокус",
        }
    }

    /// Byte-for-byte copy of `EffectPreset::ffmpeg_filter` in NexoraStudio `media.rs`.
    pub fn ffmpeg_filter(self, intensity: f64) -> String {
        let amount = if intensity.is_finite() {
            intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if amount <= 0.0001 {
            return String::new();
        }
        match self {
            Effect::None => String::new(),
            Effect::Monochrome => format!(",hue=s={:.3}", 1.0 - amount),
            Effect::WarmFilm => format!(
                ",colorbalance=rs={:.4}:gs={:.4}:bs={:.4}:rm={:.4}:gm={:.4}:bm={:.4}",
                0.08 * amount,
                0.02 * amount,
                -0.08 * amount,
                0.05 * amount,
                0.01 * amount,
                -0.05 * amount
            ),
            Effect::CoolTone => format!(
                ",colorbalance=rs={:.4}:gs={:.4}:bs={:.4}:rm={:.4}:gm={:.4}:bm={:.4}",
                -0.06 * amount,
                0.01 * amount,
                0.08 * amount,
                -0.03 * amount,
                0.01 * amount,
                0.05 * amount
            ),
            Effect::Vintage => format!(
                ",eq=brightness={:.4}:contrast={:.4}:saturation={:.4}",
                0.03 * amount,
                1.0 + 0.18 * amount,
                1.0 - 0.25 * amount
            ),
            Effect::Vignette => format!(
                ",vignette=angle={:.4}",
                std::f64::consts::PI * amount / 5.0
            ),
            Effect::Sharpen => format!(",unsharp=5:5:{:.3}:5:5:0.0", 0.65 * amount),
            Effect::SoftFocus => format!(",gblur=sigma={:.3}", 1.1 * amount),
        }
    }
}

/// NexoraStudio's clip colour subset with the exact field ranges its UI enforces.
#[derive(Clone, Debug, PartialEq)]
pub struct StudioGrade {
    pub brightness: f64,
    pub contrast: f64,
    pub saturation: f64,
    pub lift: [f64; 3],
    pub gamma: [f64; 3],
    pub gain: [f64; 3],
    pub effect: Effect,
    pub effect_intensity: f64,
}

/// Clamp for the `f64` model NexoraStudio stores in its project files.
fn clamp64(value: f64, min: f64, max: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

impl StudioGrade {
    pub fn neutral() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            lift: [0.0; 3],
            gamma: [0.0; 3],
            gain: [0.0; 3],
            effect: Effect::None,
            effect_intensity: 1.0,
        }
    }

    /// Clamps into the ranges NexoraStudio's sliders allow:
    /// brightness/lift/gamma/gain `-1..=1`, contrast/saturation `0..=3`,
    /// effect intensity `0..=1`.
    pub fn sanitized(self) -> Self {
        let limit = f64::from(OFFSET_LIMIT);
        let low = f64::from(SCALE_MIN);
        let high = f64::from(SCALE_MAX);
        Self {
            brightness: clamp64(self.brightness, -limit, limit, 0.0),
            contrast: clamp64(self.contrast, low, high, 1.0),
            saturation: clamp64(self.saturation, low, high, 1.0),
            lift: self.lift.map(|value| clamp64(value, -limit, limit, 0.0)),
            gamma: self.gamma.map(|value| clamp64(value, -limit, limit, 0.0)),
            gain: self.gain.map(|value| clamp64(value, -limit, limit, 0.0)),
            effect: self.effect,
            effect_intensity: clamp64(self.effect_intensity, 0.0, 1.0, 0.0),
        }
    }

    /// Rounds every number to six decimals so the written document is stable and a
    /// reload cannot report a phantom "was clamped" warning.
    pub fn rounded(self) -> Self {
        Self {
            brightness: round6(self.brightness),
            contrast: round6(self.contrast),
            saturation: round6(self.saturation),
            lift: self.lift.map(round6),
            gamma: self.gamma.map(round6),
            gain: self.gain.map(round6),
            effect: self.effect,
            effect_intensity: round6(self.effect_intensity),
        }
    }

    pub fn to_value(&self) -> Value {
        let grade = self.sanitized();
        Value::Object(vec![
            ("brightness".to_owned(), json_number(grade.brightness)),
            ("contrast".to_owned(), json_number(grade.contrast)),
            ("saturation".to_owned(), json_number(grade.saturation)),
            (
                "lift".to_owned(),
                Value::Array(grade.lift.iter().map(|value| json_number(*value)).collect()),
            ),
            (
                "gamma".to_owned(),
                Value::Array(grade.gamma.iter().map(|value| json_number(*value)).collect()),
            ),
            (
                "gain".to_owned(),
                Value::Array(grade.gain.iter().map(|value| json_number(*value)).collect()),
            ),
            ("effect".to_owned(), Value::string(grade.effect.key())),
            (
                "effect_intensity".to_owned(),
                json_number(grade.effect_intensity),
            ),
        ])
    }

    /// Reads a NexoraStudio clip fragment (`brightness`, `contrast`, …). Missing fields
    /// keep their neutral values, exactly like `serde(default)` on the studio side.
    pub fn from_value(value: &Value, path: &str) -> Result<(Self, Vec<String>), String> {
        let Some(object) = value.as_object() else {
            return Err(format!("{path}: ожидается объект с полями цвета NexoraStudio"));
        };
        let mut grade = Self::neutral();
        let mut warnings = Vec::new();
        let known = [
            "brightness",
            "contrast",
            "saturation",
            "lift",
            "gamma",
            "gain",
            "effect",
            "effect_intensity",
        ];
        for (key, _) in object {
            if !known.contains(&key.as_str()) {
                warnings.push(format!("{path}.{key}: поле NexoraStudio не используется"));
            }
        }
        for (key, field) in [
            ("brightness", 0usize),
            ("contrast", 1),
            ("saturation", 2),
            ("effect_intensity", 3),
        ] {
            let Some(raw) = object.iter().find(|(name, _)| name == key).map(|(_, v)| v) else {
                continue;
            };
            let Some(number) = raw.as_f64() else {
                return Err(format!("{path}.{key}: ожидается число"));
            };
            if !number.is_finite() {
                return Err(format!("{path}.{key}: число должно быть конечным"));
            }
            match field {
                0 => grade.brightness = number,
                1 => grade.contrast = number,
                2 => grade.saturation = number,
                _ => grade.effect_intensity = number,
            }
        }
        for (key, target) in [
            ("lift", &mut grade.lift),
            ("gamma", &mut grade.gamma),
            ("gain", &mut grade.gain),
        ] {
            let Some(raw) = object.iter().find(|(name, _)| name == key).map(|(_, v)| v) else {
                continue;
            };
            let Some(items) = raw.as_array() else {
                return Err(format!("{path}.{key}: ожидается массив из трёх чисел"));
            };
            if items.len() != 3 {
                return Err(format!("{path}.{key}: ожидается три числа"));
            }
            for (channel, item) in items.iter().enumerate() {
                let Some(number) = item.as_f64() else {
                    return Err(format!("{path}.{key}[{channel}]: ожидается число"));
                };
                target[channel] = number;
            }
        }
        if let Some(raw) = object.iter().find(|(name, _)| name == "effect").map(|(_, v)| v) {
            let Some(key) = raw.as_str() else {
                return Err(format!("{path}.effect: ожидается строка"));
            };
            match Effect::from_key(key) {
                Some(effect) => grade.effect = effect,
                None => {
                    warnings.push(format!(
                        "{path}.effect: неизвестный эффект \"{key}\", используется none"
                    ));
                }
            }
        }
        let sanitized = grade.clone().sanitized();
        if sanitized != grade {
            warnings.push(format!("{path}: значения вне диапазонов NexoraStudio были ограничены"));
        }
        Ok((sanitized, warnings))
    }

    /// `eq` + `colorbalance` + effect chain, formatted exactly like NexoraStudio does.
    pub fn ffmpeg_chain(&self) -> String {
        let grade = self.sanitized();
        let mut chain = format!(
            "eq=brightness={:.4}:contrast={:.4}:saturation={:.4},colorbalance=rs={:.4}:gs={:.4}:bs={:.4}:rm={:.4}:gm={:.4}:bm={:.4}:rh={:.4}:gh={:.4}:bh={:.4}",
            grade.brightness,
            grade.contrast,
            grade.saturation,
            grade.lift[0],
            grade.lift[1],
            grade.lift[2],
            grade.gamma[0],
            grade.gamma[1],
            grade.gamma[2],
            grade.gain[0],
            grade.gain[1],
            grade.gain[2]
        );
        chain.push_str(&grade.effect.ffmpeg_filter(grade.effect_intensity));
        chain
    }
}

/// Result of translating a NexoraColor grade into NexoraStudio's model.
#[derive(Clone, Debug, PartialEq)]
pub struct Transfer {
    pub grade: StudioGrade,
    /// Fields that NexoraStudio can only express approximately, with the reason.
    pub approximated: Vec<String>,
    /// Fields NexoraStudio cannot express at all.
    pub dropped: Vec<String>,
}

/// Translates a grade into NexoraStudio's model.
///
/// Exact: contrast, saturation, the three colour wheels, and shadows/midtones/highlights
/// (NexoraStudio adds them to lift/gamma/gain with the same luma weights).
/// Approximated: exposure (becomes a brightness offset), vibrance (folded into
/// saturation), temperature/tint (folded into the red/green/blue gain wheel).
/// Dropped: levels, which have no equivalent in NexoraStudio.
pub fn transfer(grade: &Grade, effect: Effect, effect_intensity: f32) -> Transfer {
    let grade = grade.sanitized();
    let mut approximated = Vec::new();
    let mut dropped = Vec::new();

    let exposure_offset = if grade.exposure.abs() > 0.0005 {
        approximated.push(format!(
            "exposure {} → brightness (линейная экспозиция заменена сдвигом)",
            grade.exposure
        ));
        (grade.exposure.exp2() - 1.0) * 0.5
    } else {
        0.0
    };
    let brightness = grade.brightness + exposure_offset;

    let mut saturation = grade.saturation;
    if grade.vibrance.abs() > 0.0005 {
        approximated.push(format!(
            "vibrance {} → saturation (вибрация складывается в насыщенность)",
            grade.vibrance
        ));
        saturation += grade.vibrance * 0.5;
    }

    let mut gain = grade.gain;
    if grade.temperature.abs() > 0.0005 || grade.tint.abs() > 0.0005 {
        approximated.push(format!(
            "temperature {} / tint {} → colorbalance gain",
            grade.temperature, grade.tint
        ));
        gain[0] += TEMPERATURE_GAIN * grade.temperature + TINT_GAIN_RB * grade.tint;
        gain[1] -= TINT_GAIN_G * grade.tint;
        gain[2] -= TEMPERATURE_GAIN * grade.temperature;
        gain[2] += TINT_GAIN_RB * grade.tint;
    }

    if !grade.levels.is_neutral() {
        dropped.push(
            "levels (уровни входа/выхода) не имеют аналога в NexoraStudio".to_owned(),
        );
    }

    let studio = StudioGrade {
        brightness,
        contrast: f64::from(grade.contrast),
        saturation: f64::from(saturation),
        lift: grade
            .lift
            .map(|value| f64::from(value + grade.shadows)),
        gamma: grade
            .gamma
            .map(|value| f64::from(value + grade.midtones)),
        gain: gain.map(|value| f64::from(value + grade.highlights)),
        effect,
        effect_intensity: f64::from(clamp_finite(effect_intensity, 0.0, 1.0, 1.0)),
    };
    Transfer {
        grade: studio.sanitized().rounded(),
        approximated,
        dropped,
    }
}

/// Full transfer document written by "Передать в NexoraStudio".
pub fn document(
    grade: &Grade,
    effect: Effect,
    effect_intensity: f32,
    preset_name: &str,
) -> Result<String, String> {
    let transfer = transfer(grade, effect, effect_intensity);
    let notes: Vec<Value> = transfer
        .approximated
        .iter()
        .chain(transfer.dropped.iter())
        .map(|text| Value::string(text))
        .collect();
    let document = Value::Object(vec![
        ("schema".to_owned(), Value::string(SCHEMA)),
        (
            "contract_version".to_owned(),
            json_number(f64::from(CONTRACT_VERSION)),
        ),
        (
            "target".to_owned(),
            Value::Object(vec![
                ("application".to_owned(), Value::string("NexoraStudio")),
                ("package".to_owned(), Value::string(STUDIO_PACKAGE)),
                ("branch".to_owned(), Value::string(STUDIO_BRANCH)),
                ("commit".to_owned(), Value::string(STUDIO_COMMIT)),
                (
                    "project_version".to_owned(),
                    json_number(f64::from(STUDIO_PROJECT_VERSION)),
                ),
                ("color_space".to_owned(), Value::string(STUDIO_COLOR_SPACE)),
            ]),
        ),
        ("preset_name".to_owned(), Value::string(preset_name)),
        (
            "studio_grade".to_owned(),
            transfer.grade.to_value(),
        ),
        (
            "ffmpeg_filter".to_owned(),
            Value::string(&transfer.grade.ffmpeg_chain()),
        ),
        ("notes".to_owned(), Value::Array(notes)),
        ("nexoracolor_grade".to_owned(), grade_mod::to_value(grade)),
    ]);
    crate::json::to_pretty(&document)
}

/// Writes the transfer document to a **new** file (existing files are never replaced)
/// and returns the path together with a one-line summary for the status bar.
pub fn save_new(
    path: &std::path::Path,
    grade: &Grade,
    effect: Effect,
    effect_intensity: f32,
    preset_name: &str,
) -> Result<(std::path::PathBuf, String), String> {
    use std::io::Write;
    let text = document(grade, effect, effect_intensity, preset_name)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| {
                format!("Не удалось создать каталог для файла NexoraStudio: {error}")
            })?;
        }
    }
    if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err("Отказ записи файла NexoraStudio через символическую ссылку".to_owned());
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| {
            format!("Не удалось создать новый файл (существующие файлы не перезаписываются): {error}")
        })?;
    if let Err(error) = file.write_all(text.as_bytes()).and_then(|_| file.sync_all()) {
        return Err(format!(
            "Не удалось записать файл NexoraStudio: {error}. Файл может быть неполным."
        ));
    }
    let transfer = transfer(grade, effect, effect_intensity);
    Ok((path.to_path_buf(), transfer_summary(&transfer)))
}

/// Compact, user-facing description of a transfer.
pub fn transfer_summary(transfer: &Transfer) -> String {
    format!(
        "NexoraStudio: {} · приближено полей: {}, потеряно: {}",
        transfer.grade.ffmpeg_chain(),
        transfer.approximated.len(),
        transfer.dropped.len()
    )
}

/// Reads back a transfer document, preferring the full-fidelity NexoraColor grade.
pub fn from_document(value: &Value) -> Result<(Grade, StudioGrade, Vec<String>), String> {
    let mut warnings = Vec::new();
    let full = value.get("nexoracolor_grade");
    let studio = value.get("studio_grade");
    let (grade, studio_grade) = match (full, studio) {
        (Some(full), _) => {
            let (grade, mut extra) = grade_mod::from_value(full, "nexoracolor_grade")?;
            warnings.append(&mut extra);
            let studio_grade = match studio {
                Some(value) => {
                    let (studio_grade, mut extra) =
                        StudioGrade::from_value(value, "studio_grade")?;
                    warnings.append(&mut extra);
                    studio_grade
                }
                None => transfer(&grade, Effect::None, 1.0).grade,
            };
            (grade, studio_grade)
        }
        (None, Some(studio)) => {
            let (studio_grade, mut extra) = StudioGrade::from_value(studio, "studio_grade")?;
            warnings.append(&mut extra);
            (
                grade_from_studio(&studio_grade),
                studio_grade,
            )
        }
        (None, None) => {
            return Err(
                "Файл не содержит ни nexoracolor_grade, ни studio_grade".to_owned(),
            )
        }
    };
    Ok((grade, studio_grade, warnings))
}

/// Best-effort conversion of a NexoraStudio grade into a NexoraColor grade
/// (the inverse of [`transfer`] for the fields that are exact).
pub fn grade_from_studio(studio: &StudioGrade) -> Grade {
    let studio = studio.clone().sanitized();
    Grade {
        exposure: 0.0,
        brightness: clamp_finite(studio.brightness as f32, -1.0, 1.0, 0.0),
        contrast: clamp_finite(studio.contrast as f32, SCALE_MIN, SCALE_MAX, 1.0),
        saturation: clamp_finite(studio.saturation as f32, SCALE_MIN, SCALE_MAX, 1.0),
        vibrance: 0.0,
        temperature: 0.0,
        tint: 0.0,
        shadows: 0.0,
        midtones: 0.0,
        highlights: 0.0,
        lift: studio.lift.map(|value| value as f32),
        gamma: studio.gamma.map(|value| value as f32),
        gain: studio.gain.map(|value| value as f32),
        levels: grade_mod::Levels::default(),
    }
    .sanitized()
}

/// Human readable summary of the audited NexoraStudio contract.
pub fn contract_summary() -> String {
    let mut text = String::new();
    text.push_str(&format!(
        "NexoraStudio: {STUDIO_REPOSITORY} ветка {STUDIO_BRANCH}, коммит {STUDIO_COMMIT}\n"
    ));
    text.push_str(&format!(
        "пакет {STUDIO_PACKAGE}, версия файла проекта {STUDIO_PROJECT_VERSION} (принимаются {STUDIO_PROJECT_VERSION_MIN}…{STUDIO_PROJECT_VERSION}), контракт цвета v{CONTRACT_VERSION}\n"
    ));
    text.push_str(&format!("цветовое пространство: {STUDIO_COLOR_SPACE}\n"));
    text.push_str(&format!(
        "поля клипа: {} (те же имена во всех версиях проекта)\n",
        STUDIO_CLIP_FIELDS.join(", ")
    ));
    text.push_str(
        "диапазоны: brightness -1..1, contrast 0..3, saturation 0..3, lift/gamma/gain -1..1,\n",
    );
    text.push_str("          effect (snake_case), effect_intensity 0..1\n");
    text.push_str(
        "канал передачи: JSON-документ с полями клипа и строкой FFmpeg eq+colorbalance;\n",
    );
    text.push_str("                 .cube LUT и IPC NexoraStudio пока не поддерживает\n");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_keys_match_studio_serde_names() {
        let keys: Vec<&str> = Effect::ALL.iter().map(|effect| effect.key()).collect();
        assert_eq!(
            keys,
            vec![
                "none",
                "monochrome",
                "warm_film",
                "cool_tone",
                "vintage",
                "vignette",
                "sharpen",
                "soft_focus"
            ]
        );
        for effect in Effect::ALL {
            assert_eq!(Effect::from_key(effect.key()), Some(effect));
            assert!(!effect.label().is_empty());
        }
        assert_eq!(Effect::from_key("kodachrome"), None);
    }

    #[test]
    fn effect_filters_match_studio_strings() {
        assert_eq!(Effect::None.ffmpeg_filter(1.0), "");
        assert_eq!(Effect::Monochrome.ffmpeg_filter(1.0), ",hue=s=0.000");
        assert_eq!(Effect::Monochrome.ffmpeg_filter(0.5), ",hue=s=0.500");
        assert_eq!(Effect::Monochrome.ffmpeg_filter(0.0), "");
        assert_eq!(Effect::Monochrome.ffmpeg_filter(f64::NAN), "");
        assert_eq!(Effect::Monochrome.ffmpeg_filter(2.0), ",hue=s=0.000");
        assert_eq!(
            Effect::Sharpen.ffmpeg_filter(1.0),
            ",unsharp=5:5:0.650:5:5:0.0"
        );
        assert_eq!(
            Effect::Vintage.ffmpeg_filter(1.0),
            ",eq=brightness=0.0300:contrast=1.1800:saturation=0.7500"
        );
        assert!(Effect::Vignette.ffmpeg_filter(1.0).starts_with(",vignette=angle=0.6283"));
    }

    #[test]
    fn neutral_grade_maps_to_neutral_studio_grade() {
        let transfer = transfer(&Grade::neutral(), Effect::None, 1.0);
        assert_eq!(transfer.grade, StudioGrade::neutral().sanitized());
        assert!(transfer.approximated.is_empty());
        assert!(transfer.dropped.is_empty());
        assert_eq!(
            transfer.grade.ffmpeg_chain(),
            "eq=brightness=0.0000:contrast=1.0000:saturation=1.0000,colorbalance=rs=0.0000:gs=0.0000:bs=0.0000:rm=0.0000:gm=0.0000:bm=0.0000:rh=0.0000:gh=0.0000:bh=0.0000"
        );
    }

    #[test]
    fn shared_fields_transfer_without_loss() {
        let mut grade = Grade::neutral();
        grade.contrast = 1.4;
        grade.saturation = 0.8;
        grade.shadows = 0.05;
        grade.midtones = -0.02;
        grade.highlights = 0.03;
        grade.lift = [0.01, -0.01, 0.0];
        grade.gamma = [0.0, 0.02, 0.0];
        grade.gain = [0.0, 0.0, 0.04];
        let transfer = transfer(&grade, Effect::Vintage, 0.5);
        assert!(transfer.approximated.is_empty());
        assert!(transfer.dropped.is_empty());
        assert!((transfer.grade.contrast - 1.4).abs() < 1e-9);
        assert!((transfer.grade.saturation - 0.8).abs() < 1e-9);
        assert!((transfer.grade.lift[0] - 0.06).abs() < 1e-6);
        assert!((transfer.grade.gamma[1] - 0.0).abs() < 1e-6);
        assert!((transfer.grade.gain[2] - 0.07).abs() < 1e-6);
        assert_eq!(transfer.grade.effect, Effect::Vintage);
        assert!(transfer
            .grade
            .ffmpeg_chain()
            .ends_with(",eq=brightness=0.0150:contrast=1.0900:saturation=0.8750"));
    }

    #[test]
    fn extras_are_reported_as_approximated_or_dropped() {
        let mut grade = Grade::neutral();
        grade.exposure = 1.0;
        grade.vibrance = 0.4;
        grade.temperature = 0.5;
        grade.tint = -0.2;
        grade.levels.black_in = 0.1;
        let transfer = transfer(&grade, Effect::None, 1.0);
        assert_eq!(transfer.approximated.len(), 3);
        assert!(transfer
            .approximated
            .iter()
            .any(|text| text.contains("exposure")));
        assert!(transfer
            .approximated
            .iter()
            .any(|text| text.contains("vibrance")));
        assert!(transfer
            .approximated
            .iter()
            .any(|text| text.contains("temperature")));
        assert_eq!(transfer.dropped.len(), 1);
        assert!(transfer.dropped[0].contains("levels"));
        // One stop of exposure becomes a +0.5 brightness offset, then gets clamped.
        assert!((transfer.grade.brightness - 0.5).abs() < 0.01);
        assert!(transfer.grade.saturation > 1.0);
        assert!(transfer.grade.gain[0] > 0.0);
        assert_eq!(transfer.grade.ffmpeg_chain().matches("eq=").count(), 1);
    }

    #[test]
    fn studio_ranges_are_enforced() {
        let studio = StudioGrade {
            brightness: 9.0,
            contrast: -3.0,
            saturation: 42.0,
            lift: [f64::NAN, 5.0, -5.0],
            gamma: [f64::INFINITY; 3],
            gain: [-1.5, 0.0, 0.5],
            effect: Effect::None,
            effect_intensity: 12.0,
        }
        .sanitized();
        assert_eq!(studio.brightness, 1.0);
        assert_eq!(studio.contrast, 0.0);
        assert_eq!(studio.saturation, 3.0);
        assert_eq!(studio.lift, [0.0, 1.0, -1.0]);
        assert_eq!(studio.gamma, [0.0, 0.0, 0.0]);
        assert_eq!(studio.gain, [-1.0, 0.0, 0.5]);
        assert_eq!(studio.effect_intensity, 1.0);
        let chain = studio.ffmpeg_chain();
        assert!(!chain.contains("NaN") && !chain.contains("inf"));
    }

    #[test]
    fn document_round_trips_through_full_fidelity_grade() {
        let mut grade = Grade::neutral();
        grade.contrast = 1.25;
        grade.temperature = 0.3;
        grade.levels.black_in = 0.05;
        grade.lift = [0.02, 0.0, -0.01];
        let text = document(&grade, Effect::WarmFilm, 0.75, "вечер").unwrap();
        let value = crate::json::parse(&text).unwrap();
        assert_eq!(value.get("schema").and_then(Value::as_str), Some(SCHEMA));
        assert_eq!(
            value.get("contract_version").and_then(Value::as_u32),
            Some(CONTRACT_VERSION)
        );
        let (restored, studio, warnings) = from_document(&value).unwrap();
        assert_eq!(restored, grade.sanitized());
        assert_eq!(studio.effect, Effect::WarmFilm);
        assert!(warnings.is_empty());
        assert!(value
            .get("ffmpeg_filter")
            .and_then(Value::as_str)
            .unwrap()
            .starts_with("eq=brightness="));
    }

    #[test]
    fn document_without_full_grade_falls_back_to_studio_fields() {
        let text = r#"{"studio_grade":{"brightness":0.1,"contrast":1.2,"saturation":0.9,"lift":[0,0,0],"gamma":[0,0,0],"gain":[0,0,0],"effect":"vintage","effect_intensity":0.5}}"#;
        let value = crate::json::parse(text).unwrap();
        let (grade, studio, warnings) = from_document(&value).unwrap();
        assert_eq!(studio.effect, Effect::Vintage);
        assert!((grade.brightness - 0.1).abs() < 1e-6);
        assert!((grade.contrast - 1.2).abs() < 1e-6);
        assert!(warnings.is_empty());
        let empty = crate::json::parse("{}").unwrap();
        assert!(from_document(&empty).is_err());
    }

    #[test]
    fn studio_fragment_reader_handles_unknown_and_broken_values() {
        let text = r#"{"brightness":0.1,"effect":"kodachrome","title":"Заголовок","gain":[1,2,3]}"#;
        let value = crate::json::parse(text).unwrap();
        let (studio, warnings) = StudioGrade::from_value(&value, "clip").unwrap();
        assert_eq!(studio.effect, Effect::None);
        assert_eq!(studio.gain, [1.0, 1.0, 1.0]);
        assert_eq!(warnings.len(), 3);
        let broken = crate::json::parse(r#"{"contrast":"высокий"}"#).unwrap();
        assert!(StudioGrade::from_value(&broken, "clip").is_err());
        let bad_triple = crate::json::parse(r#"{"gain":[1,2]}"#).unwrap();
        assert!(StudioGrade::from_value(&bad_triple, "clip").is_err());
    }

    #[test]
    fn contract_summary_mentions_the_audited_branch() {
        let summary = contract_summary();
        assert!(summary.contains(STUDIO_COMMIT));
        assert!(summary.contains(STUDIO_BRANCH));
        assert!(summary.contains("sRGB"));
    }
}
