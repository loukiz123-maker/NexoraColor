//! Integration smoke test with scripted test doubles, not real GTK or libmpv.
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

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
    fs::write(&media, b"fake media, intentionally not decoded").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
        .arg(&media)
        .env("LD_LIBRARY_PATH", &temp)
        .env("NEXORA_TEST_LOG", &log)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let lines = fs::read_to_string(&log).unwrap();
    assert!(lines.contains("render-create\n"), "{lines}");
    assert!(lines.contains("command:loadfile:"), "{lines}");
    assert!(lines.contains("command:cycle:pause"), "{lines}");
    assert!(lines.contains("command:seek:-5"), "{lines}");
    assert!(lines.contains("command:set:speed"), "{lines}");
    assert!(lines.contains("render-frame"), "{lines}");
    assert!(!lines.contains("load-before-render"), "{lines}");
    assert!(
        !lines.contains("command:set:volume"),
        "programmatic volume update should not generate a command: {lines}"
    );
    assert!(!lines.contains("terminate-before-free"), "{lines}");
    assert!(!lines.contains("terminate-with-event-waiter"), "{lines}");
    assert!(
        lines.find("render-free").unwrap() < lines.find("terminate\n").unwrap(),
        "{lines}"
    );
    assert!(media.exists(), "media must not be removed");
    let drop_log = temp.join("drop-log");
    let dropped = Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
        .env("LD_LIBRARY_PATH", &temp)
        .env("NEXORA_TEST_LOG", &drop_log)
        .env("NEXORA_TEST_DROP", &media)
        .output()
        .unwrap();
    assert!(
        dropped.status.success(),
        "{}",
        String::from_utf8_lossy(&dropped.stderr)
    );
    assert!(fs::read_to_string(drop_log)
        .unwrap()
        .contains("command:loadfile:"));
    let chooser_log = temp.join("chooser-log");
    let chooser = Command::new(env!("CARGO_BIN_EXE_nexoraplay"))
        .env("LD_LIBRARY_PATH", &temp)
        .env("NEXORA_TEST_LOG", &chooser_log)
        .env("NEXORA_TEST_CHOOSER", &media)
        .output()
        .unwrap();
    assert!(
        chooser.status.success(),
        "{}",
        String::from_utf8_lossy(&chooser.stderr)
    );
    assert!(fs::read_to_string(chooser_log)
        .unwrap()
        .contains("command:loadfile:"));
    fs::remove_dir_all(temp).unwrap();
}
