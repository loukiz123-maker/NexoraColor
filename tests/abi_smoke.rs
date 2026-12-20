//! Integration smoke test with scripted test doubles, not real GTK or libmpv.
use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn run_with_timeout(command: &mut Command) -> Output {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait().unwrap().is_some() {
            return child.wait_with_output().unwrap();
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("тестовый процесс завис при открытии или закрытии");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn compile(source: &str, output: &Path) -> bool {
    match Command::new("cc")
        .args(["-shared", "-fPIC", "-O2", source, "-o"])
        .arg(output)
        .status()
    {
        Ok(status) => {
            assert!(status.success(), "could not compile {source}");
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => panic!("cc: {e}"),
    }
}

#[test]
fn ffi_smoke_with_test_doubles() {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temp = std::env::temp_dir().join(format!("nexoraplay-abi-{}-{suffix}", std::process::id()));
    fs::create_dir(&temp).unwrap();
    if !compile("tests/fixtures/mock_gtk.c", &temp.join("libgtk-4.so.1")) {
        eprintln!("Skipping ABI smoke test: cc is unavailable");
        fs::remove_dir_all(&temp).unwrap();
        return;
    }
    assert!(compile(
        "tests/fixtures/mock_mpv.c",
        &temp.join("libmpv.so.2")
    ));
    let media = temp.join("тестовый файл.mkv");
    let log = temp.join("log");
    let subtitle = temp.join("внешние субтитры.srt");
    fs::write(&subtitle, b"1\n00:00:00,000 --> 00:00:01,000\nHello\n").unwrap();
    fs::write(&media, b"fake media, intentionally not decoded").unwrap();
    let result = run_with_timeout(
        Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
            .arg(&media)
            .env("LD_LIBRARY_PATH", &temp)
            .env("NEXORA_TEST_LOG", &log)
            .env("NEXORA_TEST_SUBTITLE", &subtitle),
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let lines = fs::read_to_string(&log).unwrap();
    assert!(lines.contains("gtk:disable-setlocale"), "{lines}");
    assert!(lines.contains("gtk:window-icon"), "{lines}");
    assert!(lines.contains("gtk:auto-render"), "{lines}");
    assert!(lines.contains("gtk:slider-warps"), "{lines}");
    assert!(
        !lines.contains("bad-render-target") && !lines.contains("bad-numeric-locale"),
        "{lines}"
    );
    assert!(lines.contains("gl:flush"), "{lines}");
    assert!(lines.contains("gl:restore-gtk-fbo"), "{lines}");
    assert!(lines.contains("render-create\n"), "{lines}");
    assert!(lines.contains("command:loadfile:"), "{lines}");
    assert!(lines.contains("command:cycle:pause"), "{lines}");
    assert!(lines.contains("command:seek:-5"), "{lines}");
    assert!(lines.contains("command:set:speed"), "{lines}");
    assert!(lines.contains("command:set:aid:5"), "{lines}");
    assert!(lines.contains("command:set:sid:2"), "{lines}");
    assert!(lines.contains("command:set:sid:no"), "{lines}");
    assert!(
        lines.contains(&format!("command:sub-add:{}:select", subtitle.display())),
        "{lines}"
    );
    assert!(lines.contains("render-frame"), "{lines}");
    assert!(!lines.contains("load-before-render"), "{lines}");
    let (before_actions, after_actions) = lines
        .split_once("gtk:actions")
        .expect("нет маркера пользовательских действий");
    assert!(
        !before_actions.contains("command:set:volume"),
        "обновление интерфейса не должно менять громкость: {lines}"
    );
    assert!(
        !before_actions.contains("command:set:aid") && !before_actions.contains("command:set:sid"),
        "обновление дорожек не должно менять выбор: {lines}"
    );
    assert!(after_actions.contains("command:set:volume:55"), "{lines}");
    for position in ["22.500", "45.000", "67.500"] {
        assert!(
            after_actions.contains(&format!("command:seek:{position}:absolute+exact")),
            "{lines}"
        );
    }
    assert!(
        after_actions.contains("gtk:fullscreen") && after_actions.contains("gtk:unfullscreen"),
        "{lines}"
    );
    assert!(!lines.contains("terminate-before-free"), "{lines}");
    assert!(!lines.contains("terminate-with-event-waiter"), "{lines}");
    assert!(
        lines.find("render-free").unwrap() < lines.find("terminate\n").unwrap(),
        "{lines}"
    );
    assert!(media.exists(), "media must not be removed");
    let drop_log = temp.join("drop-log");
    let dropped = run_with_timeout(
        Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
            .env("LD_LIBRARY_PATH", &temp)
            .env("NEXORA_TEST_LOG", &drop_log)
            .env("NEXORA_TEST_DROP", &media),
    );
    assert!(
        dropped.status.success(),
        "{}",
        String::from_utf8_lossy(&dropped.stderr)
    );
    assert!(fs::read_to_string(drop_log)
        .unwrap()
        .contains("command:loadfile:"));
    let chooser_log = temp.join("chooser-log");
    let chooser = run_with_timeout(
        Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
            .env("LD_LIBRARY_PATH", &temp)
            .env("NEXORA_TEST_LOG", &chooser_log)
            .env("NEXORA_TEST_CHOOSER", &media),
    );
    assert!(
        chooser.status.success(),
        "{}",
        String::from_utf8_lossy(&chooser.stderr)
    );
    assert!(fs::read_to_string(chooser_log)
        .unwrap()
        .contains("command:loadfile:"));
    let failed_log = temp.join("failed-log");
    let failed = run_with_timeout(
        Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
            .arg(&media)
            .env("LD_LIBRARY_PATH", &temp)
            .env("NEXORA_TEST_LOG", &failed_log)
            .env("NEXORA_TEST_FAIL_LOAD", "1"),
    );
    assert!(failed.status.success());
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("Ошибка команды loadfile <файл> replace")
    );
    let failed_lines = fs::read_to_string(failed_log).unwrap();
    assert!(
        !failed_lines.contains("command:cycle:pause"),
        "неудачная загрузка не должна считаться воспроизведением: {failed_lines}"
    );
    let async_log = temp.join("async-failed-log");
    let async_failed = run_with_timeout(
        Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
            .arg(&media)
            .env("LD_LIBRARY_PATH", &temp)
            .env("NEXORA_TEST_LOG", &async_log)
            .env("NEXORA_TEST_FAIL_LOAD_ASYNC", "1"),
    );
    assert!(async_failed.status.success());
    assert!(String::from_utf8_lossy(&async_failed.stderr)
        .contains("Команда loadfile <файл> replace не выполнена"));
    let async_lines = fs::read_to_string(async_log).unwrap();
    assert!(
        !async_lines.contains("command:cycle:pause"),
        "ошибка асинхронной загрузки должна сбросить состояние: {async_lines}"
    );
    let dialogs_log = temp.join("dialogs-log");
    let dialogs = run_with_timeout(
        Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
            .arg(&media)
            .env("LD_LIBRARY_PATH", &temp)
            .env("NEXORA_TEST_LOG", &dialogs_log)
            .env("NEXORA_TEST_SUBTITLE_OPEN", "1")
            .env("NEXORA_TEST_FILE_DIALOG_OPEN", "1"),
    );
    assert!(dialogs.status.success());
    let dialogs_lines = fs::read_to_string(dialogs_log).unwrap();
    assert!(
        dialogs_lines.contains("gtk:subtitle-dialog-destroy"),
        "{dialogs_lines}"
    );
    assert!(
        dialogs_lines.contains("gtk:file-dialog-destroy"),
        "{dialogs_lines}"
    );
    let seek_update_log = temp.join("seek-update-log");
    let seek_update = run_with_timeout(
        Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
            .arg(&media)
            .env("LD_LIBRARY_PATH", &temp)
            .env("NEXORA_TEST_LOG", &seek_update_log)
            .env("NEXORA_TEST_TRACK_SEEK", "1"),
    );
    assert!(seek_update.status.success());
    let seek_update_lines = fs::read_to_string(seek_update_log).unwrap();
    let (_, actions) = seek_update_lines.split_once("gtk:actions").unwrap();
    assert!(
        actions.matches("gtk:elapsed:1:07").count() >= 2,
        "целевое время и отложенное обновление mpv: {actions}"
    );
    let diag_log = temp.join("diag-log");
    let diag = run_with_timeout(
        Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
            .arg(&media)
            .env("LD_LIBRARY_PATH", &temp)
            .env("NEXORA_TEST_LOG", &diag_log)
            .env("NEXORAPLAY_GL_DEBUG", "1"),
    );
    assert!(diag.status.success());
    assert!(String::from_utf8_lossy(&diag.stderr)
        .contains("центральный пиксель RGBA=[10, 20, 30, 255]"));
    let seek_log = temp.join("seek-failed-log");
    let seek_failed = run_with_timeout(
        Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
            .arg(&media)
            .env("LD_LIBRARY_PATH", &temp)
            .env("NEXORA_TEST_LOG", &seek_log)
            .env("NEXORA_TEST_FAIL_SEEK", "1"),
    );
    assert!(seek_failed.status.success());
    let seek_errors = String::from_utf8_lossy(&seek_failed.stderr);
    assert!(
        seek_errors.contains("Ошибка команды seek 45.000 absolute+exact (код -4)"),
        "{seek_errors}"
    );
    let gl_log = temp.join("gl-log");
    let gl = run_with_timeout(
        Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
            .arg(&media)
            .env("LD_LIBRARY_PATH", &temp)
            .env("NEXORA_TEST_LOG", &gl_log)
            .env("NEXORA_TEST_GL_FAIL", "1"),
    );
    assert!(gl.status.success());
    assert!(String::from_utf8_lossy(&gl.stderr).contains("Не удалось создать OpenGL-поверхность"));
    assert!(!fs::read_to_string(gl_log)
        .unwrap()
        .contains("command:loadfile:"));
    fs::remove_dir_all(temp).unwrap();
}
