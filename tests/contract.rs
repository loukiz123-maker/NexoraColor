//! File-level contract tests: preset migration, NexoraStudio transfer files and
//! robustness against damaged or hostile content.
use nexoracolor::{
    autocolor::{self, AutoMode},
    grade::Grade,
    json,
    lut::Lut,
    nexora::{self, Effect},
    png,
    preset::{self, Preset, VERSION},
    Image,
};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> PathBuf {
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("системные часы")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "nexoracolor-contract-{tag}-{}-{id}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("временный каталог");
    dir
}

#[test]
fn legacy_preset_is_migrated_and_saved_in_the_current_schema() {
    let dir = temp_dir("migrate");
    let legacy = dir.join("legacy.json");
    fs::write(
        &legacy,
        r#"{"version":1,"brightness":0.15,"contrast":0.2,"saturation":-0.1,"intensity":0.75}"#,
    )
    .expect("запись старого пресета");

    let loaded = Preset::load(&legacy).expect("старый пресет читается");
    assert_eq!(loaded.migrated_from, Some(0));
    assert!((loaded.preset.grade.brightness - 0.15).abs() < 1e-6);
    assert!((loaded.preset.grade.contrast - 1.2).abs() < 1e-6);
    assert!((loaded.preset.grade.saturation - 0.9).abs() < 1e-6);
    assert!((loaded.preset.lut_mix - 0.75).abs() < 1e-6);

    let migrated = dir.join("migrated.json");
    Preset::save_new(&migrated, &loaded.preset).expect("новый пресет записан");
    let reloaded = Preset::load(&migrated).expect("новый пресет читается");
    assert_eq!(reloaded.migrated_from, None);
    assert_eq!(reloaded.preset.grade, loaded.preset.grade);
    let value = json::parse(&fs::read_to_string(&migrated).expect("файл читается"))
        .expect("корректный JSON");
    assert_eq!(value.get("version").and_then(|v| v.as_u32()), Some(VERSION));
    fs::remove_dir_all(dir).expect("очистка");
}

#[test]
fn studio_transfer_file_is_written_and_reloadable() {
    let dir = temp_dir("studio");
    let mut grade = Grade::neutral();
    grade.contrast = 1.6;
    grade.temperature = -0.3;
    grade.shadows = 0.02;
    let path = dir.join("grade.json");
    let (written, summary) =
        nexora::save_new(&path, &grade, Effect::CoolTone, 0.4, "вечер").expect("перенос записан");
    assert_eq!(written, path);
    assert!(summary.contains("colorbalance="), "{summary}");
    assert!(summary.contains("потеряно: 0"), "{summary}");

    let value = json::parse(&fs::read_to_string(&path).expect("файл читается")).expect("JSON");
    let (restored, studio, warnings) = nexora::from_document(&value).expect("документ читается");
    assert_eq!(restored, grade.sanitized());
    assert_eq!(studio.effect, Effect::CoolTone);
    assert!((studio.effect_intensity - 0.4).abs() < 1e-6);
    assert!(warnings.is_empty(), "{warnings:?}");

    // The same path must not be overwritten by a second transfer.
    assert!(nexora::save_new(&path, &grade, Effect::None, 1.0, "вечер").is_err());
    // The summary of a grade with levels reports the dropped field.
    let mut with_levels = grade;
    with_levels.levels.black_in = 0.1;
    let summary = nexora::transfer_summary(&nexora::transfer(&with_levels, Effect::None, 1.0));
    assert!(summary.contains("потеряно: 1"), "{summary}");
    fs::remove_dir_all(dir).expect("очистка");
}

#[test]
fn damaged_presets_are_rejected_without_panics() {
    let mut cases = vec![
        String::new(),
        "{".to_string(),
        "null".to_string(),
        "[]".to_string(),
        r#"{"schema":"nexoracolor/preset","version":2}"#.to_string(),
        r#"{"schema":"nexoracolor/preset","version":2,"grade":{"lift":[1,2]}}"#.to_string(),
        r#"{"schema":"nexoracolor/preset","version":2,"grade":{"lift":[1,2,"три"]}}"#.to_string(),
        r#"{"schema":"nexoracolor/preset","version":2,"grade":{},"lut":{"path":"/x.cube","size":-1}}"#
            .to_string(),
        r#"{"schema":"nexoracolor/preset","version":2,"grade":{},"lut":{"path":"/x.cube","is_3d":"да"}}"#
            .to_string(),
        r#"{"brightness":"много"}"#.to_string(),
        r#"{"schema":"nexoracolor/preset","version":2,"grade":{"contrast":1.1}}"#.to_string(),
        "\u{feff}{}".to_string(),
    ];
    // Every prefix of a valid preset must fail or succeed cleanly, never panic.
    let valid = r#"{"schema":"nexoracolor/preset","version":2,"name":"x","grade":{"contrast":1.1}}"#;
    for end in 0..valid.len() {
        if valid.is_char_boundary(end) {
            cases.push(valid[..end].to_string());
        }
    }
    let mut accepted = 0;
    for text in cases {
        match Preset::parse(&text) {
            Ok(loaded) => {
                accepted += 1;
                assert!(loaded.preset.grade.contrast.is_finite());
            }
            Err(message) => assert!(!message.is_empty(), "пустое сообщение об ошибке"),
        }
    }
    assert!(accepted >= 1, "ни один фрагмент не принят");
}

#[test]
fn grade_from_value_reports_unknown_fields_and_clamps() {
    let text = r#"{"contrast":9.0,"gamma":[0.1,0.2,0.3],"exposure":-4.0,"неизвестно":1}"#;
    let value = json::parse(text).expect("JSON");
    let (grade, warnings) = nexoracolor::grade::from_value(&value, "grade").expect("грейд");
    assert_eq!(grade.contrast, 3.0);
    assert_eq!(grade.exposure, -3.0);
    assert_eq!(grade.gamma, [0.1, 0.2, 0.3]);
    assert!(warnings.iter().any(|w| w.contains("неизвестное поле")));
    assert!(warnings
        .iter()
        .any(|w| w.contains("ограничены")));
}

#[test]
fn full_pipeline_with_lut_levels_and_warmth_is_deterministic() {
    let dir = temp_dir("pipeline");
    let mut rgba = Vec::new();
    for index in 0..64u32 {
        rgba.extend_from_slice(&[
            (index * 4) as u8,
            (255 - index * 3) as u8,
            (index * 2) as u8,
            255,
        ]);
    }
    let image = Image {
        width: 8,
        height: 8,
        rgba,
    };
    let source = dir.join("source.png");
    png::save_new(&source, &image).expect("PNG записан");
    let reloaded = png::load(&source).expect("PNG прочитан");
    assert_eq!(reloaded, image);

    let lut = Lut::parse("LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n")
        .expect("identity LUT");
    let mut grade = Grade::neutral();
    grade.levels.black_in = 0.05;
    grade.levels.white_in = 0.9;
    grade.temperature = 0.2;
    grade.contrast = 1.2;
    let first = reloaded.graded(&grade, Some(&lut), 0.5).expect("грейд");
    let second = reloaded.graded(&grade, Some(&lut), 0.5).expect("грейд");
    assert_eq!(first, second, "результат обязан быть детерминированным");
    assert_eq!(first.rgba.len(), reloaded.rgba.len());
    for (before, after) in reloaded.rgba.chunks_exact(4).zip(first.rgba.chunks_exact(4)) {
        assert_eq!(before[3], after[3], "альфа не меняется");
    }
    let mut neutral = Grade::neutral();
    neutral.levels = grade.levels;
    // Levels are the only active stage, so black and white stay at the ends.
    let stretched = reloaded.graded(&neutral, None, 0.0).expect("грейд");
    assert_ne!(stretched, reloaded);

    // Auto colour over the same frame is also reproducible.
    let one = autocolor::auto_grade(&reloaded, AutoMode::CinemaSoft, 1.0).expect("автоцвет");
    let two = autocolor::auto_grade(&reloaded, AutoMode::CinemaSoft, 1.0).expect("автоцвет");
    assert_eq!(one.grade, two.grade);
    fs::remove_dir_all(dir).expect("очистка");
}

#[test]
fn preset_save_requires_a_usable_destination() {
    let dir = temp_dir("dest");
    let blocked = dir.join("blocked");
    fs::write(&blocked, "не каталог").expect("файл-заглушка");
    let preset = preset::Preset::new("x", &Grade::neutral());
    let error = Preset::save_new(&blocked.join("preset.json"), &preset)
        .expect_err("каталог создать нельзя");
    assert!(error.contains("каталог"), "{error}");
    assert!(nexora::save_new(&blocked.join("grade.json"), &Grade::neutral(), Effect::None, 1.0, "x")
        .is_err());
    fs::remove_dir_all(dir).expect("очистка");
}
