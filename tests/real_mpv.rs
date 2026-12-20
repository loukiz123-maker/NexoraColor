//! Opt-in smoke test against the system libmpv; null outputs produce no sound
//! and do not exercise GTK, a display server or a physical audio device.
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type Handle = *mut c_void;
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Handle;
    fn dlsym(handle: Handle, name: *const c_char) -> Handle;
}
#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    reply: u64,
    data: Handle,
}
struct Mpv {
    handle: Handle,
    option: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    initialize: unsafe extern "C" fn(Handle) -> c_int,
    command: unsafe extern "C" fn(Handle, *const *const c_char) -> c_int,
    set: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    get: unsafe extern "C" fn(Handle, *const c_char, c_int, Handle) -> c_int,
    wait: unsafe extern "C" fn(Handle, f64) -> *const Event,
    terminate: unsafe extern "C" fn(Handle),
    error: unsafe extern "C" fn(c_int) -> *const c_char,
}
impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe { (self.terminate)(self.handle) }
    }
}
impl Mpv {
    unsafe fn open() -> Self {
        let mut lib = ptr::null_mut();
        for name in [c"libmpv.so.2", c"libmpv.so.1", c"libmpv.so"] {
            lib = dlopen(name.as_ptr(), 2);
            if !lib.is_null() {
                break;
            }
        }
        assert!(
            !lib.is_null(),
            "Не найдена libmpv: установите системный пакет mpv"
        );
        unsafe fn sym<T: Copy>(lib: Handle, name: &CStr) -> T {
            let value = dlsym(lib, name.as_ptr());
            assert!(
                !value.is_null(),
                "Отсутствует функция {}",
                name.to_string_lossy()
            );
            std::mem::transmute_copy(&value)
        }
        let create: unsafe extern "C" fn() -> Handle = sym(lib, c"mpv_create");
        let handle = create();
        assert!(!handle.is_null(), "Не удалось создать libmpv");
        Self {
            handle,
            option: sym(lib, c"mpv_set_option_string"),
            initialize: sym(lib, c"mpv_initialize"),
            command: sym(lib, c"mpv_command"),
            set: sym(lib, c"mpv_set_property_string"),
            get: sym(lib, c"mpv_get_property"),
            wait: sym(lib, c"mpv_wait_event"),
            terminate: sym(lib, c"mpv_terminate_destroy"),
            error: sym(lib, c"mpv_error_string"),
        }
    }
    unsafe fn check(&self, result: c_int, what: &str) {
        if result < 0 {
            let text = CStr::from_ptr((self.error)(result)).to_string_lossy();
            panic!("{what}: {text} ({result})");
        }
    }
    unsafe fn option(&self, name: &str, value: &str) {
        let n = CString::new(name).unwrap();
        let v = CString::new(value).unwrap();
        self.check((self.option)(self.handle, n.as_ptr(), v.as_ptr()), name);
    }
    unsafe fn set(&self, name: &str, value: &str) {
        let n = CString::new(name).unwrap();
        let v = CString::new(value).unwrap();
        self.check((self.set)(self.handle, n.as_ptr(), v.as_ptr()), name);
    }
    unsafe fn run(&self, args: &[&[u8]]) {
        let args: Vec<_> = args.iter().map(|a| CString::new(*a).unwrap()).collect();
        let mut pointers: Vec<_> = args.iter().map(|a| a.as_ptr()).collect();
        pointers.push(ptr::null());
        self.check(
            (self.command)(self.handle, pointers.as_ptr()),
            "mpv_command",
        );
    }
    unsafe fn get_double(&self, name: &str) -> Option<f64> {
        let mut value = 0.0f64;
        let n = CString::new(name).unwrap();
        let result = (self.get)(self.handle, n.as_ptr(), 5, (&mut value as *mut f64).cast());
        (result >= 0).then_some(value)
    }
    unsafe fn get_flag(&self, name: &str) -> Option<bool> {
        let mut value = 0i32;
        let n = CString::new(name).unwrap();
        let result = (self.get)(self.handle, n.as_ptr(), 3, (&mut value as *mut i32).cast());
        (result >= 0).then_some(value != 0)
    }
    unsafe fn load(&self, path: &Path) {
        self.run(&[b"loadfile", path.as_os_str().as_bytes(), b"replace"]);
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let event = (self.wait)(self.handle, 0.1);
            if !event.is_null() && (*event).id == 8 {
                return;
            }
            if !event.is_null() && (*event).id == 7 {
                // A replace may finish the previous file; do not treat that as
                // a failure of the new request. The deadline catches failures.
            }
        }
        panic!("Файл не открылся в libmpv за 10 секунд: {}", path.display());
    }
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn wav(path: &Path) {
    let rate = 8_000u32;
    let data_size = rate * 2 * 8; // mono, 16-bit PCM, eight seconds
    let mut data = Vec::with_capacity((44 + data_size) as usize);
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(36 + data_size).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16u32.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&rate.to_le_bytes());
    data.extend_from_slice(&(rate * 2).to_le_bytes());
    data.extend_from_slice(&2u16.to_le_bytes());
    data.extend_from_slice(&16u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&data_size.to_le_bytes());
    data.resize((44 + data_size) as usize, 0);
    fs::write(path, data).unwrap();
}

#[test]
#[ignore = "requires the real system libmpv; run explicitly with --ignored"]
fn libmpv_with_null_audio_and_video_outputs() {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temp = Temp(std::env::temp_dir().join(format!(
        "nexoraplay-real-mpv-{}-{suffix}",
        std::process::id()
    )));
    fs::create_dir(&temp.0).unwrap();
    let path = temp.0.join("проверка.wav");
    wav(&path);
    unsafe {
        let mpv = Mpv::open();
        for (key, value) in [
            ("config", "no"),
            ("vo", "null"),
            ("ao", "null"),
            ("hwdec", "no"),
            ("audio-display", "no"),
        ] {
            mpv.option(key, value);
        }
        mpv.check((mpv.initialize)(mpv.handle), "mpv_initialize");
        mpv.set("pause", "yes");
        mpv.load(&path);
        assert!(mpv.get_double("duration").unwrap_or(0.0) >= 7.5);
        assert_eq!(mpv.get_flag("pause"), Some(true));
        mpv.set("volume", "37");
        assert!((mpv.get_double("volume").unwrap_or(-1.0) - 37.0).abs() < 0.1);
        mpv.run(&[b"seek", b"3.250", b"absolute+exact"]);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && (mpv.get_double("time-pos").unwrap_or(-1.0) - 3.25).abs() > 0.5
        {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            (mpv.get_double("time-pos").unwrap_or(-1.0) - 3.25).abs() <= 0.5,
            "Перемотка не достигла 3,25 секунды"
        );
        if let Some(video) = std::env::var_os("NEXORA_TEST_VIDEO") {
            let video = PathBuf::from(video);
            assert!(video.is_file(), "Тестовый видеофайл недоступен");
            mpv.load(&video);
            println!(
                "Видео открылось через vo=null (экран и звук не проверены): {}",
                video.display()
            );
        }
        println!("WAV открылся; пауза, громкость и перемотка проверены на libmpv с null-выводами.");
    }
}
