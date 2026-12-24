//! Shared harness for the scripted GTK integration tests.
//!
//! Each harness owns a temporary directory that holds the compiled GTK double, the
//! application log, user settings and every file the scenario writes.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Distinguishes harnesses started in the same nanosecond by parallel tests.
static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

pub struct Harness {
    dir: PathBuf,
}

impl Harness {
    pub fn new(tag: &str) -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("системные часы")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "nexoracolor-{tag}-{}-{id}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("временный каталог");
        let library = dir.join("libgtk-4.so.1");
        let status = Command::new("cc")
            .args(["-shared", "-fPIC", "-O2", "tests/fixtures/mock_gtk.c", "-o"])
            .arg(&library)
            .status()
            .expect("нужен C compiler");
        assert!(status.success(), "не удалось собрать подмену GTK");
        Self { dir }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn log(&self) -> String {
        fs::read_to_string(self.path("events.log")).unwrap_or_default()
    }

    /// Runs the application with the GTK double, a fresh config directory and the
    /// scripted scenario from `NC_TEST_SCRIPT`.
    pub fn run(&self, args: &[&Path], env: &[(&str, String)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_nexoracolor"));
        for arg in args {
            command.arg(arg);
        }
        command
            .env("LD_LIBRARY_PATH", &self.dir)
            .env("NC_TEST_LOG", self.path("events.log"))
            .env("XDG_CONFIG_HOME", self.path("config"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command.spawn().expect("запуск nexoracolor");
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            match child.try_wait().expect("ожидание процесса") {
                Some(_) => break,
                None if Instant::now() > deadline => {
                    child.kill().expect("остановка процесса");
                    child.wait().expect("ожидание после kill");
                    panic!("сценарий GTK не завершился за 40 секунд");
                }
                None => thread::sleep(Duration::from_millis(20)),
            }
        }
        let output = child.wait_with_output().expect("вывод процесса");
        assert!(
            output.status.success(),
            "nexoracolor завершился с ошибкой: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        // Очистка не должна маскировать результат теста.
        if fs::remove_dir_all(&self.dir).is_err() {
            eprintln!(
                "не удалось удалить временный каталог {}",
                self.dir.display()
            );
        }
    }
}
