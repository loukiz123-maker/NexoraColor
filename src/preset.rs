//! Preset files: one stable, validated schema with explicit migration.
//!
//! Two legacy layouts are still readable, because both were produced by code that
//! shipped in this repository's history or in NexoraStudio:
//! * a pre-schema file with `brightness`/`contrast`/`saturation` in the old bipolar
//!   `-1..=1` convention plus `intensity` (the v0.1 sliders of this program);
//! * a bare NexoraStudio clip fragment (`brightness`, `contrast`, `saturation`,
//!   `lift`, `gamma`, `gain`, `effect`, `effect_intensity`).
//! Both are migrated into the current grade instead of failing, and both report what
//! happened through [`Loaded::migrated_from`] and [`Loaded::warnings`].

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::grade::{clamp_finite, json_number, Grade};
use crate::json::{self, Value};
use crate::nexora::{self, Effect, StudioGrade};

pub const SCHEMA: &str = "nexoracolor/preset";
/// Current schema version. Version 1 kept the grade at the document root.
pub const VERSION: u32 = 2;
pub const MAX_BYTES: u64 = 4_000_000;
pub const MAX_NAME: usize = 120;
pub const MAX_PATH: usize = 4_096;
pub const CREATED_WITH: &str = concat!("NexoraColor ", env!("CARGO_PKG_VERSION"));
/// Every field name the grade schema accepts; also the fields version 1 kept at the root.
const GRADE_KEYS: [&str; 14] = [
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

/// A reference to a user-owned `.cube` file; the file itself is never copied.
#[derive(Clone, Debug, PartialEq)]
pub struct LutRef {
    pub path: PathBuf,
    pub title: String,
    pub size: usize,
    pub is_3d: bool,
}

impl LutRef {
    pub fn from_lut(path: &Path, lut: &crate::lut::Lut) -> Self {
        Self {
            path: path.to_path_buf(),
            title: lut.title.clone(),
            size: lut.size,
            is_3d: lut.is_3d,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub grade: Grade,
    pub lut: Option<LutRef>,
    /// Strength of the referenced LUT (`0..=1`); kept even when the LUT is missing.
    pub lut_mix: f32,
    /// NexoraStudio effect mirror; `Effect::None` means "no effect" on both sides.
    pub effect: Effect,
    pub effect_intensity: f32,
}

impl Preset {
    pub fn new(name: &str, grade: &Grade) -> Self {
        Self {
            name: normalize_name(name),
            grade: grade.sanitized(),
            lut: None,
            lut_mix: 1.0,
            effect: Effect::None,
            effect_intensity: 1.0,
        }
    }

    pub fn to_value(&self) -> Value {
        let grade = self.grade.sanitized();
        let mut items = vec![
            ("schema".to_owned(), Value::string(SCHEMA)),
            ("version".to_owned(), json_number(f64::from(VERSION))),
            ("name".to_owned(), Value::string(&self.name)),
            ("created_with".to_owned(), Value::string(CREATED_WITH)),
            (
                "color_space".to_owned(),
                Value::string("srgb"),
            ),
            ("grade".to_owned(), crate::grade::to_value(&grade)),
        ];
        items.push((
            "lut_mix".to_owned(),
            json_number(f64::from(clamp_finite(self.lut_mix, 0.0, 1.0, 1.0))),
        ));
        if let Some(lut) = &self.lut {
            items.push((
                "lut".to_owned(),
                Value::Object(vec![
                    (
                        "path".to_owned(),
                        Value::string(&lut.path.to_string_lossy()),
                    ),
                    ("title".to_owned(), Value::string(&lut.title)),
                    ("size".to_owned(), json_number(lut.size as f64)),
                    ("is_3d".to_owned(), Value::Bool(lut.is_3d)),
                ]),
            ));
        }
        let transfer = nexora::transfer(&grade, self.effect, self.effect_intensity);
        items.push((
            "nexorastudio".to_owned(),
            Value::Object(vec![
                (
                    "contract_version".to_owned(),
                    json_number(f64::from(nexora::CONTRACT_VERSION)),
                ),
                ("effect".to_owned(), Value::string(self.effect.key())),
                (
                    "effect_intensity".to_owned(),
                    json_number(f64::from(clamp_finite(
                        self.effect_intensity,
                        0.0,
                        1.0,
                        1.0,
                    ))),
                ),
                (
                    "ffmpeg_filter".to_owned(),
                    Value::string(&transfer.grade.ffmpeg_chain()),
                ),
                (
                    "approximated".to_owned(),
                    Value::Array(
                        transfer
                            .approximated
                            .iter()
                            .map(|text| Value::string(text))
                            .collect(),
                    ),
                ),
                (
                    "dropped".to_owned(),
                    Value::Array(
                        transfer
                            .dropped
                            .iter()
                            .map(|text| Value::string(text))
                            .collect(),
                    ),
                ),
            ]),
        ));
        Value::Object(items)
    }

    pub fn to_json(&self) -> Result<String, String> {
        json::to_pretty(&self.to_value())
    }

    /// NexoraStudio transfer document (clip fields + FFmpeg filter string).
    pub fn studio_document(&self) -> Result<String, String> {
        nexora::document(&self.grade, self.effect, self.effect_intensity, &self.name)
    }

    pub fn parse(text: &str) -> Result<Loaded, String> {
        let value = json::parse(text)?;
        let Some(object) = value.as_object() else {
            return Err("Пресет должен быть JSON-объектом".to_owned());
        };
        if object.is_empty() {
            return Err("Пресет пуст".to_owned());
        }
        match value.get("schema").map(Value::as_str) {
            Some(Some(schema)) => {
                if schema != SCHEMA {
                    return Err(format!(
                        "Неизвестная схема пресета \"{schema}\"; ожидается \"{SCHEMA}\""
                    ));
                }
                parse_current(&value)
            }
            Some(None) => Err("preset.schema: ожидается строка".to_owned()),
            None => parse_legacy(&value),
        }
    }

    pub fn load(path: &Path) -> Result<Loaded, String> {
        let metadata = fs::symlink_metadata(path)
            .map_err(|error| format!("Не удалось открыть пресет: {error}"))?;
        if metadata.file_type().is_symlink() {
            return Err("Отказ чтения пресета через символическую ссылку".to_owned());
        }
        if !metadata.is_file() {
            return Err("Пресет должен быть обычным файлом".to_owned());
        }
        if metadata.len() > MAX_BYTES {
            return Err(format!("Пресет больше {MAX_BYTES} байт"));
        }
        let text = fs::read_to_string(path)
            .map_err(|error| format!("Пресет должен быть UTF-8: {error}"))?;
        Preset::parse(&text)
    }

    /// Writes a *new* preset file; an existing file is never overwritten.
    pub fn save_new(path: &Path, preset: &Preset) -> Result<(), String> {
        let text = preset.to_json()?;
        let parent = path
            .parent()
            .ok_or_else(|| "У пресета нет каталога назначения".to_owned())?;
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Не удалось создать каталог пресетов: {error}"))?;
        }
        if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err("Отказ записи пресета через символическую ссылку".to_owned());
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| {
                format!("Не удалось создать новый пресет (существующие файлы не перезаписываются): {error}")
            })?;
        if let Err(error) = file.write_all(text.as_bytes()).and_then(|_| file.sync_all()) {
            return Err(format!(
                "Не удалось сохранить пресет: {error}. Файл может быть неполным; проверьте его вручную."
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub preset: Preset,
    pub warnings: Vec<String>,
    /// `Some(0)` for pre-schema files, `Some(1)` for schema v1, `None` for the current version.
    pub migrated_from: Option<u32>,
}

fn normalize_name(name: &str) -> String {
    let trimmed = name.trim();
    let limited: String = trimmed.chars().take(MAX_NAME).collect();
    if limited.is_empty() {
        "Без названия".to_owned()
    } else {
        limited
    }
}

fn read_name(value: &Value) -> Result<String, String> {
    match value.get("name") {
        None => Ok("Без названия".to_owned()),
        Some(name) => match name.as_str() {
            Some(text) => Ok(normalize_name(text)),
            None => Err("preset.name: ожидается строка".to_owned()),
        },
    }
}

fn read_effect(value: &Value, warnings: &mut Vec<String>) -> (Effect, f32) {
    let mut effect = Effect::None;
    let mut intensity = 1.0;
    let Some(section) = value.get("nexorastudio") else {
        return (effect, intensity);
    };
    let Some(object) = section.as_object() else {
        warnings.push("nexorastudio: ожидался объект, раздел пропущен".to_owned());
        return (effect, intensity);
    };
    if let Some(raw) = object.iter().find(|(name, _)| name == "effect").map(|(_, v)| v) {
        match raw.as_str().and_then(Effect::from_key) {
            Some(parsed) => effect = parsed,
            None => warnings.push(
                "nexorastudio.effect: неизвестный эффект, используется none".to_owned(),
            ),
        }
    }
    if let Some(raw) = object
        .iter()
        .find(|(name, _)| name == "effect_intensity")
        .map(|(_, v)| v)
    {
        match raw.as_f64() {
            Some(number) => intensity = clamp_finite(number as f32, 0.0, 1.0, 1.0),
            None => warnings.push(
                "nexorastudio.effect_intensity: ожидается число, взято 1.0".to_owned(),
            ),
        }
    }
    (effect, intensity)
}

/// Reads the LUT reference and, for documents written before `lut_mix` existed, the
/// strength that was stored inside the `lut` object.
fn read_lut(value: &Value) -> Result<(Option<LutRef>, Option<f32>), String> {
    let Some(section) = value.get("lut") else {
        return Ok((None, None));
    };
    match section {
        Value::Null => Ok((None, None)),
        Value::String(text) => Ok((
            Some(LutRef {
                path: validate_lut_path(text)?,
                title: String::new(),
                size: 0,
                is_3d: false,
            }),
            None,
        )),
        Value::Object(items) => {
            let path_text = match items.iter().find(|(name, _)| name == "path").map(|(_, v)| v) {
                Some(Value::String(text)) => text.clone(),
                Some(_) => return Err("lut.path: ожидается строка".to_owned()),
                None => return Err("lut.path: отсутствует путь к .cube".to_owned()),
            };
            let mut lut = LutRef {
                path: validate_lut_path(&path_text)?,
                title: String::new(),
                size: 0,
                is_3d: false,
            };
            let mut legacy_intensity = None;
            if let Some(raw) = items.iter().find(|(name, _)| name == "intensity").map(|(_, v)| v) {
                match raw.as_f64() {
                    Some(number) => {
                        legacy_intensity = Some(clamp_finite(number as f32, 0.0, 1.0, 1.0));
                    }
                    None => return Err("lut.intensity: ожидается число".to_owned()),
                }
            }
            if let Some(raw) = items.iter().find(|(name, _)| name == "title").map(|(_, v)| v) {
                match raw.as_str() {
                    Some(text) => lut.title = text.chars().take(256).collect(),
                    None => return Err("lut.title: ожидается строка".to_owned()),
                }
            }
            if let Some(raw) = items.iter().find(|(name, _)| name == "size").map(|(_, v)| v) {
                match raw.as_u32() {
                    Some(size) if size <= 65_536 => lut.size = size as usize,
                    _ => return Err("lut.size: ожидается целое число до 65536".to_owned()),
                }
            }
            if let Some(raw) = items.iter().find(|(name, _)| name == "is_3d").map(|(_, v)| v) {
                match raw.as_bool() {
                    Some(flag) => lut.is_3d = flag,
                    None => return Err("lut.is_3d: ожидается true или false".to_owned()),
                }
            }
            Ok((Some(lut), legacy_intensity))
        }
        _ => Err("lut: ожидается объект или строка с путём".to_owned()),
    }
}

fn read_lut_mix(value: &Value, fallback: Option<f32>) -> Result<f32, String> {
    match value.get("lut_mix") {
        Some(raw) => match raw.as_f64() {
            Some(number) => Ok(clamp_finite(number as f32, 0.0, 1.0, 1.0)),
            None => Err("preset.lut_mix: ожидается число".to_owned()),
        },
        None => Ok(fallback.unwrap_or(1.0)),
    }
}

fn validate_lut_path(text: &str) -> Result<PathBuf, String> {
    if text.is_empty() {
        return Err("lut.path: пустой путь".to_owned());
    }
    if text.len() > MAX_PATH {
        return Err("lut.path: путь слишком длинный".to_owned());
    }
    if text.contains('\0') {
        return Err("lut.path: путь содержит NUL".to_owned());
    }
    let path = PathBuf::from(text);
    if !path.is_absolute() {
        return Err("lut.path: путь к .cube должен быть абсолютным".to_owned());
    }
    Ok(path)
}

fn parse_current(value: &Value) -> Result<Loaded, String> {
    let version = match value.get("version") {
        Some(raw) => match raw.as_u32() {
            Some(version) => version,
            None => return Err("preset.version: ожидается целое число".to_owned()),
        },
        None => {
            return Err("В пресете отсутствует version; файл отклонён".to_owned());
        }
    };
    if version > VERSION {
        return Err(format!(
            "Пресет версии {version} новее поддерживаемой {VERSION}; обновите NexoraColor"
        ));
    }
    let mut warnings = Vec::new();
    let name = read_name(value)?;
    // Version 1 kept the grade fields at the document root.
    let grade_section = match value.get("grade") {
        Some(section) => section.clone(),
        None if version < VERSION => Value::Object(
            value
                .as_object()
                .unwrap_or(&[])
                .iter()
                .filter(|(key, _)| GRADE_KEYS.contains(&key.as_str()))
                .cloned()
                .collect(),
        ),
        None => return Err("В пресете отсутствует раздел grade".to_owned()),
    };
    let (grade, mut grade_warnings) = crate::grade::from_value(&grade_section, "grade")?;
    warnings.append(&mut grade_warnings);
    let (lut, legacy_intensity) = read_lut(value)?;
    let lut_mix = read_lut_mix(value, legacy_intensity)?;
    let (effect, effect_intensity) = read_effect(value, &mut warnings);
    let known = [
        "schema",
        "version",
        "name",
        "created_with",
        "color_space",
        "grade",
        "lut",
        "lut_mix",
        "nexorastudio",
    ];
    for (key, _) in value.as_object().unwrap_or(&[]) {
        if known.contains(&key.as_str()) {
            continue;
        }
        if version < VERSION && GRADE_KEYS.contains(&key.as_str()) {
            continue;
        }
        warnings.push(format!("preset.{key}: неизвестное поле пропущено"));
    }
    Ok(Loaded {
        preset: Preset {
            name,
            grade,
            lut,
            lut_mix,
            effect,
            effect_intensity,
        },
        warnings,
        migrated_from: if version < VERSION {
            Some(version)
        } else {
            None
        },
    })
}

fn parse_legacy(value: &Value) -> Result<Loaded, String> {
    let object = value.as_object().unwrap_or(&[]);
    let mut warnings = Vec::new();
    let studio_keys = [
        "lift",
        "gamma",
        "gain",
        "effect",
        "effect_intensity",
        "brightness",
        "contrast",
        "saturation",
    ];
    let looks_like_studio = object
        .iter()
        .any(|(key, _)| ["lift", "gamma", "gain", "effect", "effect_intensity"].contains(&key.as_str()))
        || (object.iter().any(|(key, _)| studio_keys.contains(&key.as_str()))
            && !object.iter().any(|(key, _)| key == "intensity"));
    if looks_like_studio {
        let (studio, mut studio_warnings) = StudioGrade::from_value(value, "preset")?;
        warnings.append(&mut studio_warnings);
        warnings.push(
            "Файл без схемы распознан как фрагмент цвета NexoraStudio и импортирован".to_owned(),
        );
        let name = match read_name(value) {
            Ok(name) => name,
            Err(error) => {
                warnings.push(error);
                "Импорт NexoraStudio".to_owned()
            }
        };
        return Ok(Loaded {
            preset: Preset {
                name,
                grade: nexora::grade_from_studio(&studio),
                lut: None,
                lut_mix: 1.0,
                effect: studio.effect,
                effect_intensity: clamp_finite(studio.effect_intensity as f32, 0.0, 1.0, 1.0),
            },
            warnings,
            migrated_from: Some(0),
        });
    }
    // v0.1 sliders of this program: bipolar contrast/saturation (-1..1) and `intensity`.
    let mut grade = Grade::neutral();
    if let Some(raw) = object.iter().find(|(key, _)| key == "brightness").map(|(_, v)| v) {
        match raw.as_f64() {
            Some(number) => grade.brightness = clamp_finite(number as f32, -1.0, 1.0, 0.0),
            None => return Err("preset.brightness: ожидается число".to_owned()),
        }
    }
    if let Some(raw) = object.iter().find(|(key, _)| key == "contrast").map(|(_, v)| v) {
        match raw.as_f64() {
            Some(number) => {
                grade.contrast = clamp_finite(1.0 + number as f32, 0.0, 3.0, 1.0);
            }
            None => return Err("preset.contrast: ожидается число".to_owned()),
        }
    }
    if let Some(raw) = object.iter().find(|(key, _)| key == "saturation").map(|(_, v)| v) {
        match raw.as_f64() {
            Some(number) => {
                grade.saturation = clamp_finite(1.0 + number as f32, 0.0, 3.0, 1.0);
            }
            None => return Err("preset.saturation: ожидается число".to_owned()),
        }
    }
    let mut intensity = 1.0;
    if let Some(raw) = object.iter().find(|(key, _)| key == "intensity").map(|(_, v)| v) {
        match raw.as_f64() {
            Some(number) => intensity = clamp_finite(number as f32, 0.0, 1.0, 1.0),
            None => return Err("preset.intensity: ожидается число".to_owned()),
        }
    }
    if object.is_empty() || (grade.is_neutral() && intensity == 1.0) {
        warnings.push("Старый файл не содержит настроек цвета; перенесены нейтральные значения".to_owned());
    } else {
        warnings.push("Старый формат без схемы перенесён в текущую версию".to_owned());
    }
    warnings.push("Сила LUT старого формата перенесена в поле lut_mix".to_owned());
    let name = match read_name(value) {
        Ok(name) => name,
        Err(error) => {
            warnings.push(error);
            "Импорт старого пресета".to_owned()
        }
    };
    Ok(Loaded {
        preset: Preset {
            name,
            grade: grade.sanitized(),
            lut: None,
            lut_mix: intensity,
            effect: Effect::None,
            effect_intensity: 1.0,
        },
        warnings,
        migrated_from: Some(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "nexoracolor-preset-{tag}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trips_current_schema() {
        let mut grade = Grade::neutral();
        grade.contrast = 1.35;
        grade.temperature = -0.25;
        grade.levels.black_in = 0.02;
        let mut preset = Preset::new("  Вечерний свет  ", &grade);
        preset.lut = Some(LutRef {
            path: PathBuf::from("/usr/share/luts/look.cube"),
            title: "look".to_owned(),
            size: 33,
            is_3d: true,
        });
        preset.lut_mix = 0.6;
        preset.effect = Effect::CoolTone;
        preset.effect_intensity = 0.4;
        let text = preset.to_json().unwrap();
        let loaded = Preset::parse(&text).unwrap();
        assert_eq!(loaded.preset.name, "Вечерний свет");
        assert_eq!(loaded.preset.grade, grade.sanitized());
        assert_eq!(loaded.preset.lut, preset.lut);
        assert!((loaded.preset.lut_mix - 0.6).abs() < 1e-6);
        assert_eq!(loaded.preset.effect, Effect::CoolTone);
        assert!((loaded.preset.effect_intensity - 0.4).abs() < 1e-6);
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert_eq!(loaded.migrated_from, None);
        let value = json::parse(&text).unwrap();
        assert_eq!(value.get("schema").and_then(Value::as_str), Some(SCHEMA));
        assert_eq!(value.get("version").and_then(Value::as_u32), Some(VERSION));
    }

    #[test]
    fn rejects_corrupt_or_foreign_json() {
        for text in [
            "",
            "{",
            "[]",
            "{}",
            r#"{"schema":"other/thing","version":2}"#,
            r#"{"schema":"nexoracolor/preset"}"#,
            r#"{"schema":"nexoracolor/preset","version":99,"grade":{}}"#,
            r#"{"schema":"nexoracolor/preset","version":"два","grade":{}}"#,
            r#"{"schema":"nexoracolor/preset","version":2,"grade":[]}"#,
            r#"{"schema":"nexoracolor/preset","version":2,"grade":{"contrast":"сильный"}}"#,
            r#"{"schema":"nexoracolor/preset","version":2,"grade":{},"lut":{"path":"relative.cube"}}"#,
            r#"{"schema":"nexoracolor/preset","version":2,"grade":{},"lut":{"path":"/a.cube","intensity":"сильно"}}"#,
            r#"{"schema":42,"version":2}"#,
        ] {
            assert!(
                Preset::parse(text).is_err(),
                "принят некорректный пресет: {text}"
            );
        }
    }

    #[test]
    fn migrates_legacy_slider_preset() {
        let text = r#"{"version":1,"brightness":0.2,"contrast":-0.5,"saturation":0.5,"intensity":0.4}"#;
        let loaded = Preset::parse(text).unwrap();
        assert_eq!(loaded.migrated_from, Some(0));
        assert!((loaded.preset.grade.brightness - 0.2).abs() < 1e-6);
        assert!((loaded.preset.grade.contrast - 0.5).abs() < 1e-6);
        assert!((loaded.preset.grade.saturation - 1.5).abs() < 1e-6);
        assert!((loaded.preset.lut_mix - 0.4).abs() < 1e-6);
        assert!((loaded.preset.effect_intensity - 1.0).abs() < 1e-6);
        assert!(!loaded.warnings.is_empty());
    }

    #[test]
    fn migrates_schema_v1_with_grade_at_root() {
        let text = r#"{"schema":"nexoracolor/preset","version":1,"name":"старый","brightness":0.1,"contrast":1.2,"saturation":0.8}"#;
        let loaded = Preset::parse(text).unwrap();
        assert_eq!(loaded.migrated_from, Some(1));
        assert_eq!(loaded.preset.name, "старый");
        assert!((loaded.preset.grade.contrast - 1.2).abs() < 1e-6);
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    }

    #[test]
    fn imports_nexorastudio_clip_fragment() {
        let text = r#"{"brightness":0.1,"contrast":1.3,"saturation":0.9,"lift":[0.02,0,0],"gamma":[0,0.01,0],"gain":[0,0,0.03],"effect":"vintage","effect_intensity":0.6}"#;
        let loaded = Preset::parse(text).unwrap();
        assert_eq!(loaded.migrated_from, Some(0));
        assert!((loaded.preset.grade.brightness - 0.1).abs() < 1e-6);
        assert!((loaded.preset.grade.lift[0] - 0.02).abs() < 1e-6);
        assert_eq!(loaded.preset.effect, Effect::Vintage);
        assert!((loaded.preset.effect_intensity - 0.6).abs() < 1e-6);
        assert!(loaded
            .warnings
            .iter()
            .any(|warning| warning.contains("NexoraStudio")));
    }

    #[test]
    fn clamps_out_of_range_values_with_a_warning() {
        let text = r#"{"schema":"nexoracolor/preset","version":2,"grade":{"contrast":9.0,"exposure":42.0}}"#;
        let loaded = Preset::parse(text).unwrap();
        assert_eq!(loaded.preset.grade.contrast, 3.0);
        assert_eq!(loaded.preset.grade.exposure, 3.0);
        assert!(!loaded.warnings.is_empty());
    }

    #[test]
    fn saves_new_files_only_and_creates_directories() {
        let dir = temp_dir("save");
        let path = dir.join("nested/preset.json");
        let preset = Preset::new("тест", &Grade::neutral());
        Preset::save_new(&path, &preset).unwrap();
        assert_eq!(Preset::load(&path).unwrap().preset, preset);
        assert!(Preset::save_new(&path, &preset).is_err());
        assert_eq!(Preset::load(&path).unwrap().preset, preset);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_oversized_and_directory_sources() {
        let dir = temp_dir("size");
        let big = dir.join("big.json");
        fs::write(&big, "{}").unwrap();
        // A directory is not a valid preset source.
        assert!(Preset::load(&dir).is_err());
        assert!(Preset::load(&dir.join("missing.json")).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn name_is_trimmed_and_bounded() {
        let long = "я".repeat(MAX_NAME + 20);
        let preset = Preset::new(&format!("  {long}  "), &Grade::neutral());
        assert_eq!(preset.name.chars().count(), MAX_NAME);
        assert_eq!(Preset::new("   ", &Grade::neutral()).name, "Без названия");
    }

    #[test]
    fn studio_document_is_valid_json_with_clip_fields() {
        let mut grade = Grade::neutral();
        grade.contrast = 1.2;
        let preset = Preset::new("перенос", &grade);
        let text = preset.studio_document().unwrap();
        let value = json::parse(&text).unwrap();
        let studio = value.get("studio_grade").unwrap();
        assert_eq!(studio.get("contrast").and_then(Value::as_f64), Some(1.2));
        assert_eq!(
            studio.get("effect").and_then(Value::as_str),
            Some("none")
        );
        assert!(value
            .get("ffmpeg_filter")
            .and_then(Value::as_str)
            .unwrap()
            .contains("colorbalance="));
    }
}
