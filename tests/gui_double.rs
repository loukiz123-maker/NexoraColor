//! GTK interactions are simulated; PNG and LUT processing use the real code.
use nexoracolor::{png, Image};
use std::{
    fs,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[test]
fn mocked_gtk_drives_real_image_lut_and_export() {
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("nexoracolor-gui-{}-{id}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let gtk = dir.join("libgtk-4.so.1");
    let status = Command::new("cc")
        .args(["-shared", "-fPIC", "-O2", "tests/fixtures/mock_gtk.c", "-o"])
        .arg(&gtk)
        .status()
        .expect("нужен C compiler");
    assert!(status.success());
    let source = dir.join("input.png");
    let out = dir.join("new.png");
    let lut = dir.join("look.cube");
    let log = dir.join("events.log");
    let image = Image {
        width: 1,
        height: 1,
        rgba: vec![0, 64, 255, 200],
    };
    png::save_new(&source, &image).unwrap();
    let original = fs::read(&source).unwrap();
    fs::write(&lut, "LUT_1D_SIZE 2\n1 1 1\n0 0 0\n").unwrap();
    let other = dir.join("other.cube");
    fs::write(&other, "LUT_1D_SIZE 2\n0 0 0\n1 1 1\n").unwrap();
    let cfg = dir.join("config/nexoracolor/luts.tsv");
    nexoracolor::library::save(
        &cfg,
        &[nexoracolor::library::Entry {
            path: other,
            favorite: false,
        }],
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_nexoracolor"))
        .arg(&source)
        .env("LD_LIBRARY_PATH", &dir)
        .env("NC_TEST_LUT", &lut)
        .env("NC_TEST_OUTPUT", &out)
        .env("NC_TEST_LOG", &log)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("GUI double timed out");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let res = child.wait_with_output().unwrap();
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
    let lines = fs::read_to_string(&log).unwrap();
    assert!(lines.contains("window-icon"), "{lines}");
    assert!(lines.contains("pixel:0,64,255,200"), "{lines}");
    assert!(lines.contains("pixel:255,217,26,200"), "{lines}");
    let (before, after) = lines.split_once("gtk:search").unwrap();
    assert!(
        before.contains("combo:other.cube") && after.contains("combo:look.cube"),
        "{lines}"
    );
    assert!(!after.contains("combo:other.cube"), "{lines}");
    assert_eq!(png::load(&out).unwrap().rgba, vec![255, 217, 26, 200]);
    assert_eq!(fs::read(&source).unwrap(), original);
    let entries = nexoracolor::library::load(&dir.join("config/nexoracolor/luts.tsv")).unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().find(|e| e.path == lut).unwrap().favorite);
    fs::remove_dir_all(dir).unwrap();
}
