//! End-to-end scenarios for auto colour, history, presets and the NexoraStudio transfer.
//!
//! GTK is the scripted double from `tests/fixtures/mock_gtk.c`; PNG, LUT, JSON, the
//! pixel pipeline and every file write are the real implementations.
mod common;

use common::Harness;
use nexoracolor::{
    autocolor::{self, AutoMode},
    grade::Grade,
    json,
    nexora::{self, Effect},
    png,
    preset::Preset,
    Image,
};
use std::path::Path;

/// 48×32 frame with a warm cast, a dark end and a bright end: enough for auto colour.
fn warm_frame() -> Image {
    let mut rgba = Vec::with_capacity(48 * 32 * 4);
    for y in 0..32u32 {
        for x in 0..48u32 {
            let base = (8 + x * 5 + y * 2).min(250) as u8;
            rgba.extend_from_slice(&[
                base,
                base.saturating_sub(12),
                base.saturating_sub(26),
                255,
            ]);
        }
    }
    Image {
        width: 48,
        height: 32,
        rgba,
    }
}

fn write_frame(dir: &Path, name: &str, image: &Image) -> std::path::PathBuf {
    let path = dir.join(name);
    png::save_new(&path, image).expect("запись исходного PNG");
    path
}

fn grade_from_preset(path: &Path) -> Grade {
    Preset::load(path).expect("пресет читается").preset.grade
}

#[test]
fn auto_colour_undo_redo_and_export_are_consistent() {
    let harness = Harness::new("auto");
    let image = warm_frame();
    let source = write_frame(&harness.path(""), "source.png", &image);
    let first = harness.path("auto.png");
    let undone = harness.path("undone.png");
    let redone = harness.path("redone.png");

    harness.run(
        &[&source],
        &[
            (
                "NC_TEST_SCRIPT",
                "click:Авто: нейтральный баланс,click:Сохранить как PNG,click:↶ Отменить,click:Сохранить как PNG,click:↷ Повторить,click:Сохранить как PNG".to_string(),
            ),
            (
                "NC_TEST_SAVE_SEQ",
                format!(
                    "{},{},{}",
                    first.display(),
                    undone.display(),
                    redone.display()
                ),
            ),
        ],
    );

    let log = harness.log();
    assert!(!log.contains("click-missing"), "{log}");
    assert!(!log.contains("script-unknown"), "{log}");

    // The scenario analysed the preview, which for a 48×32 frame is the frame itself.
    let suggestion = autocolor::auto_grade(&image, AutoMode::NeutralBalance, 1.0)
        .expect("автоцвет считается");
    let expected = image
        .graded(&suggestion.grade, None, 1.0)
        .expect("грейд применяется");
    assert_eq!(png::load(&first).expect("первый экспорт"), expected);
    assert_ne!(expected, image, "автоцвет обязан изменить тёплый кадр");

    // Undo returned to the state the image was opened with (neutral grade).
    assert_eq!(png::load(&undone).expect("после отмены"), image);
    // Redo reproduced the automatic result exactly.
    assert_eq!(png::load(&redone).expect("после повтора"), expected);

    assert!(log.contains("Авто: нейтральный баланс"), "{log}");
    assert!(log.contains("Отменено:"), "{log}");
    assert!(log.contains("Повторено:"), "{log}");
}

#[test]
fn preset_round_trip_and_studio_transfer() {
    let harness = Harness::new("preset");
    let image = warm_frame();
    let source = write_frame(&harness.path(""), "source.png", &image);
    let preset_path = harness.path("look.json");
    let studio_path = harness.path("studio.json");

    harness.run(
        &[&source],
        &[
            (
                "NC_TEST_SCRIPT",
                // rows: 2 = «Контраст», 5 = «Температура», 10 = «Уровни: чёрное»
                "set:2=150,set:5=40,set:10=12,click:Сохранить пресет,click:Сброс,click:Загрузить пресет,click:Передать в NexoraStudio"
                    .to_string(),
            ),
            (
                "NC_TEST_PRESET_OUT",
                preset_path.display().to_string(),
            ),
            (
                "NC_TEST_PRESET_IN",
                preset_path.display().to_string(),
            ),
            (
                "NC_TEST_STUDIO_SEQ",
                studio_path.display().to_string(),
            ),
        ],
    );

    let log = harness.log();
    assert!(!log.contains("click-missing"), "{log}");
    assert!(log.contains("Пресет «look» загружен."), "{log}");
    assert!(log.contains("Передано в NexoraStudio:"), "{log}");

    let grade = grade_from_preset(&preset_path);
    assert!((grade.contrast - 1.5).abs() < 1e-6, "{grade:?}");
    assert!((grade.temperature - 0.4).abs() < 1e-6, "{grade:?}");
    assert!((grade.levels.black_in - 0.12).abs() < 1e-6, "{grade:?}");

    let document = json::parse(
        &std::fs::read_to_string(&studio_path).expect("файл NexoraStudio создан"),
    )
    .expect("корректный JSON");
    let (restored, studio, warnings) =
        nexora::from_document(&document).expect("документ NexoraStudio читается");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(restored, grade, "полный грейд переносится без потерь");
    assert_eq!(studio.effect, Effect::None);
    assert!((studio.contrast - 1.5).abs() < 1e-6);
    assert!(studio.gain[0] > 0.05, "тепло уходит в канал gain: {studio:?}");
    let filter = studio.ffmpeg_chain();
    assert!(filter.starts_with("eq=brightness="), "{filter}");
    assert!(filter.contains("colorbalance=rs="), "{filter}");
    let written = document
        .get("ffmpeg_filter")
        .and_then(|value| value.as_str())
        .expect("строка FFmpeg в файле");
    assert_eq!(written, filter);
}

#[test]
fn numeric_fields_are_clamped_and_reject_garbage() {
    let harness = Harness::new("entry");
    let image = warm_frame();
    let source = write_frame(&harness.path(""), "source.png", &image);
    let preset_path = harness.path("clamped.json");

    harness.run(
        &[&source],
        &[
            (
                "NC_TEST_SCRIPT",
                "entry:2=999,entry:2=abc,entry:5=-500,click:Сохранить пресет".to_string(),
            ),
            (
                "NC_TEST_PRESET_OUT",
                preset_path.display().to_string(),
            ),
        ],
    );

    let log = harness.log();
    assert!(log.contains("ограничено диапазоном"), "{log}");
    assert!(log.contains("Введите число"), "{log}");
    let grade = grade_from_preset(&preset_path);
    // 999 % is clamped to the 300 % top of the contrast slider.
    assert_eq!(grade.contrast, 3.0);
    // -500 % is clamped to the -100 % bottom of the temperature slider.
    assert_eq!(grade.temperature, -1.0);
}

#[test]
fn invalid_preset_file_is_reported_without_crashing() {
    let harness = Harness::new("broken-preset");
    let image = warm_frame();
    let source = write_frame(&harness.path(""), "source.png", &image);
    let broken = harness.path("broken.json");
    std::fs::write(&broken, "{\"schema\": \"nexoracolor/preset\", \"version\": 2, ").expect("битый файл");
    let preset_path = harness.path("after-error.json");

    harness.run(
        &[&source],
        &[
            (
                "NC_TEST_SCRIPT",
                "click:Загрузить пресет,click:Сохранить пресет".to_string(),
            ),
            ("NC_TEST_PRESET_IN", broken.display().to_string()),
            (
                "NC_TEST_PRESET_OUT",
                preset_path.display().to_string(),
            ),
        ],
    );

    let log = harness.log();
    assert!(log.contains("Пресет не загружен:"), "{log}");
    // The application kept working and produced a neutral preset afterwards.
    let grade = grade_from_preset(&preset_path);
    assert_eq!(grade, Grade::neutral().sanitized());
}
