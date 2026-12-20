mod ffi;
mod tracks;

use ffi::{Api, GlFbo, GlInit, MpvEndFile, MpvProperty, Ptr, RenderParam};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, CStr, CString, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::ptr::{self, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tracks::{Kind as TrackKind, Track};

const APP_ID: &str = "io.github.loukiz123_maker.NexoraPlay";
const FLAG_HANDLES_OPEN: c_uint = 1 << 2;
const FORMAT_FLAG: c_int = 3;
const FORMAT_DOUBLE: c_int = 5;
const FORMAT_NODE: c_int = 6;
const EVENT_COMMAND_REPLY: c_int = 5;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const EVENT_PROPERTY_CHANGE: c_int = 22;

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "�")).expect("NUL removed")
}
fn time_text(seconds: f64) -> String {
    let seconds = if seconds.is_finite() && seconds > 0.0 {
        seconds as u64
    } else {
        0
    };
    let hours = seconds / 3600;
    if hours == 0 {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    } else {
        format!("{}:{:02}:{:02}", hours, seconds % 3600 / 60, seconds % 60)
    }
}

// File paths are deliberately not printed in logs; retain actionable
// numeric/flag parameters for other commands.
fn command_description(args: &[&[u8]]) -> String {
    let private = matches!(args.first().copied(), Some(b"loadfile" | b"sub-add"));
    args.iter()
        .enumerate()
        .map(|(i, arg)| {
            if private && i == 1 {
                "<файл>".to_owned()
            } else {
                String::from_utf8_lossy(arg)
                    .chars()
                    .map(|ch| if ch.is_control() { ' ' } else { ch })
                    .take(120)
                    .collect()
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}

#[derive(Debug)]
enum PlayerEvent {
    CommandReply {
        request_id: u64,
        error: c_int,
    },
    FileLoaded,
    Tracks(Vec<Track>),
    End {
        reason: c_int,
        error: c_int,
    },
    Property {
        name: PropertyName,
        value: PropertyValue,
    },
}
#[derive(Debug)]
enum PropertyName {
    Duration,
    TimePos,
    Pause,
    Mute,
    Volume,
}
#[derive(Debug)]
enum PropertyValue {
    Double(Option<f64>),
    Flag(Option<bool>),
}

// mpv_wait_event is not documented as safe on the OpenGL render thread.
// Copy each event on a dedicated thread, never sending libmpv-owned pointers
// to GTK. Bound the queue so a blocked UI cannot consume unlimited memory.
unsafe fn copy_event(event: *const ffi::MpvEvent) -> Option<PlayerEvent> {
    if event.is_null() {
        return None;
    }
    match (*event).id {
        EVENT_COMMAND_REPLY => Some(PlayerEvent::CommandReply {
            request_id: (*event).reply_userdata,
            error: (*event).error,
        }),
        EVENT_FILE_LOADED => Some(PlayerEvent::FileLoaded),
        EVENT_END_FILE if !(*event).data.is_null() => {
            let data = &*((*event).data as *const MpvEndFile);
            Some(PlayerEvent::End {
                reason: data.reason,
                error: data.error,
            })
        }
        EVENT_PROPERTY_CHANGE if !(*event).data.is_null() => {
            let p = &*((*event).data as *const MpvProperty);
            if p.name.is_null() {
                return None;
            }
            let property_name = CStr::from_ptr(p.name).to_bytes();
            if property_name == b"track-list" {
                let copied = if p.format == FORMAT_NODE && !p.data.is_null() {
                    tracks::copy_track_list(p.data.cast())
                } else {
                    Vec::new()
                };
                return Some(PlayerEvent::Tracks(copied));
            }
            let name = match property_name {
                b"duration" => PropertyName::Duration,
                b"time-pos" => PropertyName::TimePos,
                b"pause" => PropertyName::Pause,
                b"mute" => PropertyName::Mute,
                b"volume" => PropertyName::Volume,
                _ => return None,
            };
            let value = match name {
                PropertyName::Duration | PropertyName::TimePos | PropertyName::Volume => {
                    let val = if !p.data.is_null() && p.format == FORMAT_DOUBLE {
                        Some(*(p.data as *const f64))
                    } else {
                        None
                    };
                    PropertyValue::Double(val)
                }
                PropertyName::Pause | PropertyName::Mute => {
                    let val = if !p.data.is_null() && p.format == FORMAT_FLAG {
                        Some(*(p.data as *const c_int) != 0)
                    } else {
                        None
                    };
                    PropertyValue::Flag(val)
                }
            };
            Some(PlayerEvent::Property { name, value })
        }
        _ => None,
    }
}
fn start_event_thread(
    wait: unsafe extern "C" fn(Ptr, f64) -> *const ffi::MpvEvent,
    mpv: Ptr,
) -> Result<(mpsc::Receiver<PlayerEvent>, Arc<AtomicBool>, JoinHandle<()>), String> {
    let (sender, receiver) = mpsc::sync_channel(256);
    let running = Arc::new(AtomicBool::new(true));
    let alive = Arc::clone(&running);
    let handle = mpv as usize; // Valid until the worker is stopped and joined.
    let worker = thread::Builder::new()
        .name("nexoraplay-mpv".into())
        .spawn(move || {
            while alive.load(Ordering::Acquire) {
                let raw = unsafe { wait(handle as Ptr, 0.1) };
                if let Some(mut event) = unsafe { copy_event(raw) } {
                    // Property updates may be superseded; do not drop load/error events.
                    let important = !matches!(event, PlayerEvent::Property { .. });
                    loop {
                        match sender.try_send(event) {
                            Ok(()) => break,
                            Err(mpsc::TrySendError::Disconnected(_)) => return,
                            Err(mpsc::TrySendError::Full(e)) => {
                                if !important || !alive.load(Ordering::Acquire) {
                                    break;
                                }
                                event = e;
                                thread::sleep(Duration::from_millis(2));
                            }
                        }
                    }
                }
            }
        })
        .map_err(|e| format!("Не удалось запустить обработчик libmpv: {e}"))?;
    Ok((receiver, running, worker))
}

struct State {
    api: Api,
    mpv: Ptr,
    render: Ptr,
    app: Ptr,
    window: Ptr,
    area: Ptr,
    status: Ptr,
    title: Ptr,
    pause_button: Ptr,
    mute_button: Ptr,
    audio_combo: Ptr,
    subtitle_combo: Ptr,
    subtitle_button: Ptr,
    audio_handler: usize,
    subtitle_handler: usize,
    audio_ids: Vec<i64>,
    subtitle_ids: Vec<i64>,
    media_loaded: bool,
    media_generation: u64,
    subtitle_dialog_generation: Option<u64>,
    file_dialog: Ptr,
    subtitle_dialog: Ptr,
    seek: Ptr,
    elapsed: Ptr,
    total: Ptr,
    volume: Ptr,
    fullscreen: bool,
    closed: bool,
    seek_updating: bool,
    seek_hold_until: Option<Instant>,
    deferred_time: Option<Option<f64>>,
    volume_updating: bool,
    seek_handler: usize,
    volume_handler: usize,
    duration: f64,
    has_media: bool,
    ended: bool,
    current_file: Option<PathBuf>,
    pending: Option<PathBuf>,
    needs_frame: Box<AtomicBool>,
    render_logged: bool,
    gl_debug: bool,
    gl_debug_last: Option<Instant>,
    timer: c_uint,
    request_id: u64,
    pending_commands: HashMap<u64, String>,
    load_request_id: Option<u64>,
    events: mpsc::Receiver<PlayerEvent>,
    event_running: Arc<AtomicBool>,
    event_thread: Option<JoinHandle<()>>,
}

impl State {
    unsafe fn create(api: Api) -> Result<Box<Self>, String> {
        let mpv = (api.mpv.mpv_create)();
        if mpv.is_null() {
            return Err("Не удалось создать движок libmpv.".into());
        }
        let result = (|| {
            for (name, value) in [
                ("vo", "libmpv"),
                ("hwdec", "no"),
                ("config", "no"),
                ("osc", "no"),
                ("input-default-bindings", "no"),
                ("ytdl", "no"),
                ("demuxer-max-bytes", "64MiB"),
                ("demuxer-max-back-bytes", "16MiB"),
            ] {
                let result =
                    (api.mpv.mpv_set_option_string)(mpv, c(name).as_ptr(), c(value).as_ptr());
                if result < 0 {
                    return Err(format!(
                        "Ошибка настройки libmpv ({name}): {}",
                        api.error(result)
                    ));
                }
            }
            let result = (api.mpv.mpv_initialize)(mpv);
            if result < 0 {
                return Err(format!(
                    "Не удалось запустить libmpv: {}",
                    api.error(result)
                ));
            }
            for (name, format) in [
                ("time-pos", FORMAT_DOUBLE),
                ("duration", FORMAT_DOUBLE),
                ("pause", FORMAT_FLAG),
                ("mute", FORMAT_FLAG),
                ("volume", FORMAT_DOUBLE),
                ("track-list", FORMAT_NODE),
            ] {
                let result = (api.mpv.mpv_observe_property)(mpv, 0, c(name).as_ptr(), format);
                if result < 0 {
                    return Err(format!(
                        "Не удалось отслеживать {name}: {}",
                        api.error(result)
                    ));
                }
            }
            Ok(())
        })();
        if let Err(err) = result {
            (api.mpv.mpv_terminate_destroy)(mpv);
            return Err(err);
        }
        let (events, event_running, event_thread) =
            match start_event_thread(api.mpv.mpv_wait_event, mpv) {
                Ok(worker) => worker,
                Err(error) => {
                    (api.mpv.mpv_terminate_destroy)(mpv);
                    return Err(error);
                }
            };
        Ok(Box::new(Self {
            api,
            mpv,
            render: null_mut(),
            app: null_mut(),
            window: null_mut(),
            area: null_mut(),
            status: null_mut(),
            title: null_mut(),
            pause_button: null_mut(),
            mute_button: null_mut(),
            audio_combo: null_mut(),
            subtitle_combo: null_mut(),
            subtitle_button: null_mut(),
            audio_handler: 0,
            subtitle_handler: 0,
            audio_ids: Vec::new(),
            subtitle_ids: Vec::new(),
            media_loaded: false,
            media_generation: 0,
            subtitle_dialog_generation: None,
            file_dialog: null_mut(),
            subtitle_dialog: null_mut(),
            seek: null_mut(),
            elapsed: null_mut(),
            total: null_mut(),
            volume: null_mut(),
            fullscreen: false,
            closed: false,
            seek_updating: false,
            seek_hold_until: None,
            deferred_time: None,
            volume_updating: false,
            seek_handler: 0,
            volume_handler: 0,
            duration: 0.0,
            has_media: false,
            ended: false,
            current_file: None,
            pending: None,
            needs_frame: Box::new(AtomicBool::new(false)),
            render_logged: false,
            gl_debug: std::env::var_os("NEXORAPLAY_GL_DEBUG").as_deref()
                == Some(std::ffi::OsStr::new("1")),
            gl_debug_last: None,
            timer: 0,
            request_id: 0,
            pending_commands: HashMap::new(),
            load_request_id: None,
            events,
            event_running,
            event_thread: Some(event_thread),
        }))
    }
    unsafe fn status(&self, text: &str) {
        eprintln!("NexoraPlay: {text}");
        if !self.status.is_null() {
            (self.api.gtk.gtk_label_set_text)(self.status, c(text).as_ptr());
        }
    }
    unsafe fn command_bytes(&mut self, args: &[&[u8]]) -> Option<u64> {
        if self.closed || self.mpv.is_null() {
            return None;
        }
        let description = command_description(args);
        let args = match args
            .iter()
            .map(|v| CString::new(*v))
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(args) => args,
            Err(_) => {
                self.status("Недопустимое имя файла или параметр.");
                return None;
            }
        };
        let mut pointers: Vec<*const c_char> = args.iter().map(|s| s.as_ptr()).collect();
        pointers.push(ptr::null());
        self.request_id = self.request_id.wrapping_add(1).max(1);
        let result = (self.api.mpv.mpv_command_async)(self.mpv, self.request_id, pointers.as_ptr());
        if result < 0 {
            self.status(&format!(
                "Ошибка команды {description} (код {result}): {}",
                self.api.error(result)
            ));
            None
        } else {
            // Replies are consumed on the GTK thread. Bound diagnostic memory
            // even if a broken engine never delivers replies.
            if self.pending_commands.len() >= 1024 {
                if let Some(oldest) = self.pending_commands.keys().min().copied() {
                    self.pending_commands.remove(&oldest);
                }
            }
            self.pending_commands.insert(self.request_id, description);
            Some(self.request_id)
        }
    }
    unsafe fn command(&mut self, args: &[&str]) {
        let values: Vec<&[u8]> = args.iter().map(|v| v.as_bytes()).collect();
        let _ = self.command_bytes(&values);
    }
    unsafe fn open_path(&mut self, path: PathBuf) {
        if !path.is_file() {
            self.status(&format!(
                "Файл не найден или недоступен: {}",
                path.display()
            ));
            return;
        }
        self.media_generation = self.media_generation.wrapping_add(1);
        self.media_loaded = false;
        self.seek_hold_until = None;
        self.deferred_time = None;
        self.clear_tracks();
        self.pending = Some(path);
        self.has_media = false;
        self.duration = 0.0;
        if !self.seek.is_null() {
            (self.api.gtk.gtk_widget_set_sensitive)(self.seek, 0);
            (self.api.gtk.gtk_label_set_text)(self.elapsed, c"0:00".as_ptr());
            (self.api.gtk.gtk_label_set_text)(self.total, c"0:00".as_ptr());
            (self.api.gtk.g_signal_handler_block)(self.seek, self.seek_handler);
            (self.api.gtk.gtk_range_set_value)(self.seek, 0.0);
            (self.api.gtk.g_signal_handler_unblock)(self.seek, self.seek_handler);
        }
        if !self.render.is_null() {
            self.load_pending();
        } else {
            self.status("Подготовка видеоповерхности…");
        }
    }
    unsafe fn load_pending(&mut self) {
        if let Some(path) = self.pending.take() {
            let label = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            (self.api.gtk.gtk_label_set_text)(self.title, c(&label).as_ptr());
            self.status("Открытие файла…");
            self.command(&["set", "pause", "no"]);
            self.load_request_id =
                self.command_bytes(&[b"loadfile", path.as_os_str().as_bytes(), b"replace"]);
            self.current_file = Some(path);
            self.has_media = self.load_request_id.is_some();
            self.ended = !self.has_media;
        }
    }
    unsafe fn initialize_render(&mut self) {
        let g = &self.api.gtk;
        (g.gtk_gl_area_make_current)(self.area);
        if !(g.gtk_gl_area_get_error)(self.area).is_null() {
            self.status(
                "Не удалось создать OpenGL-поверхность. Проверьте драйвер и сеанс Wayland/X11.",
            );
            return;
        }
        if !self.render.is_null() {
            return;
        }
        let api = c("opengl");
        let mut init = GlInit {
            get_proc_address: Some(ffi::gl_proc),
            ctx: null_mut(),
            extra_exts: null_mut(),
        };
        let mut params = [
            RenderParam {
                kind: 1,
                data: api.as_ptr() as Ptr,
            },
            RenderParam {
                kind: 2,
                data: (&mut init as *mut GlInit).cast(),
            },
            RenderParam {
                kind: 0,
                data: null_mut(),
            },
        ];
        let result = (self.api.mpv.mpv_render_context_create)(
            &mut self.render,
            self.mpv,
            params.as_mut_ptr(),
        );
        if result < 0 {
            self.render = null_mut();
            self.status(&format!(
                "Не удалось подготовить видео OpenGL: {}",
                self.api.error(result)
            ));
            return;
        }
        let data = (&*self.needs_frame as *const AtomicBool) as Ptr;
        (self.api.mpv.mpv_render_context_set_update_callback)(
            self.render,
            Some(frame_available),
            data,
        );
        self.load_pending();
    }
    unsafe fn cleanup_render(&mut self) {
        if self.render.is_null() {
            return;
        }
        (self.api.gtk.gtk_gl_area_make_current)(self.area);
        (self.api.mpv.mpv_render_context_set_update_callback)(self.render, None, null_mut());
        (self.api.mpv.mpv_render_context_free)(self.render);
        self.render = null_mut();
    }
    unsafe fn render_frame(&mut self) {
        if self.render.is_null() {
            return;
        }
        let get = ffi::gl_proc(null_mut(), c"glGetIntegerv".as_ptr());
        if get.is_null() {
            self.status("Драйвер OpenGL не предоставляет glGetIntegerv.");
            return;
        }
        let get: unsafe extern "C" fn(c_uint, *mut c_int) = std::mem::transmute(get);
        let mut fbo = 0;
        get(0x8CA6, &mut fbo); // GL_FRAMEBUFFER_BINDING
        let scale = (self.api.gtk.gtk_widget_get_scale_factor)(self.area).max(1);
        let w = (self.api.gtk.gtk_widget_get_width)(self.area)
            .saturating_mul(scale)
            .max(1);
        let h = (self.api.gtk.gtk_widget_get_height)(self.area)
            .saturating_mul(scale)
            .max(1);
        if !self.render_logged {
            let get_version = ffi::gl_proc(null_mut(), c"glGetString".as_ptr());
            let version = if get_version.is_null() {
                "недоступна".into()
            } else {
                let get_version: unsafe extern "C" fn(c_uint) -> *const c_char =
                    std::mem::transmute(get_version);
                let text = get_version(0x1F02); // GL_VERSION
                if text.is_null() {
                    "недоступна".into()
                } else {
                    CStr::from_ptr(text).to_string_lossy().into_owned()
                }
            };
            eprintln!("NexoraPlay: GTK GLArea: framebuffer={fbo}, размер={w}x{h}, GL={version}, декодирование hwdec=no");
            if fbo == 0 {
                eprintln!("NexoraPlay: предупреждение: GTK GLArea вернула framebuffer 0; проверьте графический драйвер.");
            }
            self.render_logged = true;
        }
        let mut fbo = GlFbo {
            fbo,
            w,
            h,
            internal_format: 0,
        };
        let mut flip = 1i32;
        let mut params = [
            RenderParam {
                kind: 3,
                data: (&mut fbo as *mut GlFbo).cast(),
            },
            RenderParam {
                kind: 4,
                data: (&mut flip as *mut i32).cast(),
            },
            RenderParam {
                kind: 0,
                data: null_mut(),
            },
        ];
        let result = (self.api.mpv.mpv_render_context_render)(self.render, params.as_mut_ptr());
        // mpv may change the framebuffer binding; restore GTK's target.
        let bind = ffi::gl_proc(null_mut(), c"glBindFramebuffer".as_ptr());
        if !bind.is_null() {
            let bind: unsafe extern "C" fn(c_uint, c_uint) = std::mem::transmute(bind);
            bind(0x8D40, fbo.fbo as c_uint); // GL_FRAMEBUFFER
        }
        if self.gl_debug
            && self.media_loaded
            && self
                .gl_debug_last
                .map_or(true, |last| last.elapsed() >= Duration::from_secs(2))
        {
            self.gl_debug_last = Some(Instant::now());
            let check = ffi::gl_proc(null_mut(), c"glCheckFramebufferStatus".as_ptr());
            let read = ffi::gl_proc(null_mut(), c"glReadPixels".as_ptr());
            if !check.is_null() && !read.is_null() && !bind.is_null() {
                let check: unsafe extern "C" fn(c_uint) -> c_uint = std::mem::transmute(check);
                let read: unsafe extern "C" fn(c_int, c_int, c_int, c_int, c_uint, c_uint, Ptr) =
                    std::mem::transmute(read);
                let mut pixel = [0u8; 4];
                let status = check(0x8D40);
                read(
                    w / 2,
                    h / 2,
                    1,
                    1,
                    0x1908,
                    0x1401,
                    pixel.as_mut_ptr().cast(),
                ); // RGBA, UNSIGNED_BYTE
                eprintln!("NexoraPlay: GL диагностика: framebuffer={}; статус=0x{status:x}; центральный пиксель RGBA={pixel:?}; код render={result}", fbo.fbo);
            } else {
                eprintln!("NexoraPlay: GL диагностика: функции чтения framebuffer недоступны");
            }
        }
        // GTK composites the GLArea texture from another context. Ensure mpv's
        // writes have been submitted before GTK consumes it (no glFinish).
        let flush = ffi::gl_proc(null_mut(), c"glFlush".as_ptr());
        if !flush.is_null() {
            let flush: unsafe extern "C" fn() = std::mem::transmute(flush);
            flush();
        }
        if result < 0 {
            self.status(&format!(
                "Ошибка отображения видео: {}",
                self.api.error(result)
            ));
        }
    }
    unsafe fn poll(&mut self) {
        if self.closed {
            return;
        }
        for _ in 0..128 {
            let Ok(event) = self.events.try_recv() else {
                break;
            };
            match event {
                PlayerEvent::CommandReply { request_id, error } => {
                    let description = self
                        .pending_commands
                        .remove(&request_id)
                        .unwrap_or_else(|| format!("#{}", request_id));
                    if error >= 0 {
                        continue;
                    }
                    if self.load_request_id == Some(request_id) {
                        self.load_request_id = None;
                        self.has_media = false;
                        self.ended = true;
                        self.media_loaded = false;
                        self.clear_tracks();
                        (self.api.gtk.gtk_button_set_label)(
                            self.pause_button,
                            c"Воспроизвести".as_ptr(),
                        );
                    }
                    self.status(&format!(
                        "Команда {description} не выполнена (код {error}): {}",
                        self.api.error(error)
                    ))
                }
                PlayerEvent::FileLoaded => {
                    self.load_request_id = None;
                    self.media_loaded = true;
                    if !self.subtitle_button.is_null() && self.subtitle_dialog_generation.is_none()
                    {
                        (self.api.gtk.gtk_widget_set_sensitive)(self.subtitle_button, 1);
                    }
                    self.status("Воспроизведение");
                }
                PlayerEvent::Tracks(tracks) => {
                    if self.has_media {
                        self.update_tracks(&tracks);
                    }
                }
                PlayerEvent::End { reason, error } if reason == 4 || reason == 0 => {
                    self.ended = true;
                    (self.api.gtk.gtk_button_set_label)(
                        self.pause_button,
                        c"Воспроизвести".as_ptr(),
                    );
                    if reason == 4 {
                        self.media_loaded = false;
                        self.clear_tracks();
                        self.status(&format!("Не удалось воспроизвести файл: {}. Проверьте доступ к файлу и кодеки mpv.", self.api.error(error)));
                    } else {
                        self.status("Воспроизведение завершено");
                    }
                }
                PlayerEvent::Property { name, value } => self.property(name, value),
                _ => (),
            }
        }
        if self
            .seek_hold_until
            .is_some_and(|until| Instant::now() >= until)
        {
            self.seek_hold_until = None;
            if let Some(value) = self.deferred_time.take() {
                self.property(PropertyName::TimePos, PropertyValue::Double(value));
            }
        }
        if !self.area.is_null() && self.needs_frame.swap(false, Ordering::AcqRel) {
            (self.api.gtk.gtk_gl_area_queue_render)(self.area);
        }
    }
    unsafe fn clear_tracks(&mut self) {
        self.audio_ids.clear();
        self.subtitle_ids.clear();
        if self.audio_combo.is_null() {
            return;
        }
        let g = &self.api.gtk;
        (g.g_signal_handler_block)(self.audio_combo, self.audio_handler);
        (g.gtk_combo_box_text_remove_all)(self.audio_combo);
        (g.gtk_combo_box_text_append_text)(self.audio_combo, c"Нет аудиодорожек".as_ptr());
        (g.gtk_combo_box_set_active)(self.audio_combo, 0);
        (g.g_signal_handler_unblock)(self.audio_combo, self.audio_handler);
        (g.gtk_widget_set_sensitive)(self.audio_combo, 0);
        (g.g_signal_handler_block)(self.subtitle_combo, self.subtitle_handler);
        (g.gtk_combo_box_text_remove_all)(self.subtitle_combo);
        (g.gtk_combo_box_text_append_text)(self.subtitle_combo, c"Отключены".as_ptr());
        (g.gtk_combo_box_set_active)(self.subtitle_combo, 0);
        (g.g_signal_handler_unblock)(self.subtitle_combo, self.subtitle_handler);
        (g.gtk_widget_set_sensitive)(self.subtitle_combo, 0);
        (g.gtk_widget_set_sensitive)(self.subtitle_button, 0);
    }
    unsafe fn update_tracks(&mut self, tracks: &[Track]) {
        if self.audio_combo.is_null() {
            return;
        }
        let g = &self.api.gtk;
        (g.g_signal_handler_block)(self.audio_combo, self.audio_handler);
        (g.gtk_combo_box_text_remove_all)(self.audio_combo);
        self.audio_ids.clear();
        (g.gtk_combo_box_text_append_text)(self.audio_combo, c"Без аудио".as_ptr());
        let mut selected_audio = 0;
        for track in tracks.iter().filter(|t| t.kind == TrackKind::Audio) {
            self.audio_ids.push(track.id);
            if track.selected {
                selected_audio = self.audio_ids.len() as c_int;
            }
            (g.gtk_combo_box_text_append_text)(self.audio_combo, c(&track.label()).as_ptr());
        }
        (g.gtk_combo_box_set_active)(self.audio_combo, selected_audio);
        (g.g_signal_handler_unblock)(self.audio_combo, self.audio_handler);
        (g.gtk_widget_set_sensitive)(self.audio_combo, (!self.audio_ids.is_empty()) as c_int);
        (g.g_signal_handler_block)(self.subtitle_combo, self.subtitle_handler);
        (g.gtk_combo_box_text_remove_all)(self.subtitle_combo);
        (g.gtk_combo_box_text_append_text)(self.subtitle_combo, c"Отключены".as_ptr());
        self.subtitle_ids.clear();
        let mut selected_subtitle = 0;
        for track in tracks.iter().filter(|t| t.kind == TrackKind::Subtitle) {
            self.subtitle_ids.push(track.id);
            if track.selected {
                selected_subtitle = self.subtitle_ids.len() as c_int;
            }
            (g.gtk_combo_box_text_append_text)(self.subtitle_combo, c(&track.label()).as_ptr());
        }
        (g.gtk_combo_box_set_active)(self.subtitle_combo, selected_subtitle);
        (g.g_signal_handler_unblock)(self.subtitle_combo, self.subtitle_handler);
        (g.gtk_widget_set_sensitive)(
            self.subtitle_combo,
            (!self.subtitle_ids.is_empty()) as c_int,
        );
    }
    unsafe fn property(&mut self, name: PropertyName, value: PropertyValue) {
        match (name, value) {
            (PropertyName::Duration, PropertyValue::Double(val)) => {
                self.duration = val.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
                (self.api.gtk.gtk_label_set_text)(
                    self.total,
                    c(&time_text(self.duration)).as_ptr(),
                );
                (self.api.gtk.gtk_widget_set_sensitive)(self.seek, (self.duration > 0.0) as c_int);
            }
            (PropertyName::TimePos, PropertyValue::Double(val)) => {
                let pos = val.filter(|v| v.is_finite()).unwrap_or(0.0).max(0.0);
                if self
                    .seek_hold_until
                    .is_some_and(|until| Instant::now() < until)
                {
                    self.deferred_time = Some(val);
                    return;
                }
                self.seek_hold_until = None;
                self.deferred_time = None;
                (self.api.gtk.gtk_label_set_text)(self.elapsed, c(&time_text(pos)).as_ptr());
                self.seek_updating = true;
                (self.api.gtk.g_signal_handler_block)(self.seek, self.seek_handler);
                (self.api.gtk.gtk_range_set_value)(
                    self.seek,
                    if self.duration > 0.0 {
                        (pos / self.duration * 1000.0).clamp(0.0, 1000.0)
                    } else {
                        0.0
                    },
                );
                (self.api.gtk.g_signal_handler_unblock)(self.seek, self.seek_handler);
                self.seek_updating = false;
            }
            (PropertyName::Pause, PropertyValue::Flag(Some(paused))) => {
                (self.api.gtk.gtk_button_set_label)(
                    self.pause_button,
                    c(if paused || self.ended || !self.has_media {
                        "Воспроизвести"
                    } else {
                        "Пауза"
                    })
                    .as_ptr(),
                );
            }
            (PropertyName::Mute, PropertyValue::Flag(Some(muted))) => {
                (self.api.gtk.gtk_button_set_label)(
                    self.mute_button,
                    c(if muted {
                        "Без звука"
                    } else {
                        "Звук"
                    })
                    .as_ptr(),
                );
            }
            (PropertyName::Volume, PropertyValue::Double(Some(volume))) if volume.is_finite() => {
                self.volume_updating = true;
                (self.api.gtk.g_signal_handler_block)(self.volume, self.volume_handler);
                (self.api.gtk.gtk_range_set_value)(self.volume, volume.clamp(0.0, 100.0));
                (self.api.gtk.g_signal_handler_unblock)(self.volume, self.volume_handler);
                self.volume_updating = false;
            }
            _ => (),
        }
    }
    unsafe fn shutdown(&mut self) {
        self.event_running.store(false, Ordering::Release);
        if let Some(worker) = self.event_thread.take() {
            if worker.join().is_err() {
                eprintln!("NexoraPlay: ошибка завершения потока libmpv");
            }
        }
        if !self.mpv.is_null() {
            (self.api.mpv.mpv_terminate_destroy)(self.mpv);
            self.mpv = null_mut();
        }
    }
    unsafe fn toggle_pause(&mut self) {
        if self.ended {
            if let Some(path) = self.current_file.clone() {
                self.open_path(path);
            }
        } else if self.has_media {
            self.command(&["cycle", "pause"]);
        }
    }
    unsafe fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        if self.fullscreen {
            (self.api.gtk.gtk_window_fullscreen)(self.window);
        } else {
            (self.api.gtk.gtk_window_unfullscreen)(self.window);
        }
    }
}

unsafe extern "C" fn frame_available(data: Ptr) {
    if !data.is_null() {
        (*(data as *const AtomicBool)).store(true, Ordering::Release);
    }
}
unsafe extern "C" fn on_realize(_: Ptr, data: Ptr) {
    (*(data as *mut State)).initialize_render();
}
unsafe extern "C" fn on_unrealize(_: Ptr, data: Ptr) {
    (*(data as *mut State)).cleanup_render();
}
unsafe extern "C" fn on_render(_: Ptr, _: Ptr, data: Ptr) -> c_int {
    (*(data as *mut State)).render_frame();
    1
}
unsafe extern "C" fn on_timer(data: Ptr) -> c_int {
    let s = &mut *(data as *mut State);
    s.poll();
    (!s.closed) as c_int
}
unsafe extern "C" fn on_close(_: Ptr, data: Ptr) -> c_int {
    // Destroy outstanding native dialogs before the application state disappears.
    // Do not hold a Rust borrow across GTK calls that may dispatch callbacks.
    let (file_dialog, subtitle_dialog, destroy, unref) = {
        let s = &mut *(data as *mut State);
        s.closed = true;
        s.cleanup_render();
        if s.timer != 0 {
            (s.api.gtk.g_source_remove)(s.timer);
            s.timer = 0;
        }
        let file = std::mem::replace(&mut s.file_dialog, null_mut());
        let subtitle = std::mem::replace(&mut s.subtitle_dialog, null_mut());
        s.subtitle_dialog_generation = None;
        (
            file,
            subtitle,
            s.api.gtk.gtk_native_dialog_destroy,
            s.api.gtk.g_object_unref,
        )
    };
    for dialog in [file_dialog, subtitle_dialog] {
        if !dialog.is_null() {
            destroy(dialog);
            unref(dialog);
        }
    }
    0
}
unsafe extern "C" fn on_open_button(_: Ptr, data: Ptr) {
    // Native dialogs may emit signals during show; don't hold a state borrow.
    let (dialog, show) = {
        let s = &mut *(data as *mut State);
        if s.closed || !s.file_dialog.is_null() {
            return;
        }
        let dialog = (s.api.gtk.gtk_file_chooser_native_new)(
            c"Открыть файл".as_ptr(),
            s.window,
            0,
            c"Открыть".as_ptr(),
            c"Отмена".as_ptr(),
        );
        if dialog.is_null() {
            s.status("Не удалось открыть системный диалог файлов.");
            return;
        }
        s.file_dialog = dialog;
        s.api
            .connect(dialog, "response", on_file_response as *const (), data);
        (dialog, s.api.gtk.gtk_native_dialog_show)
    };
    show(dialog);
}
unsafe extern "C" fn on_file_response(dialog: Ptr, response: c_int, data: Ptr) {
    let s = &mut *(data as *mut State);
    if s.file_dialog != dialog {
        return;
    }
    s.file_dialog = null_mut();
    if response == -3 && !s.closed {
        // GTK_RESPONSE_ACCEPT
        let file = (s.api.gtk.gtk_file_chooser_get_file)(dialog);
        if !file.is_null() {
            let path = (s.api.gtk.g_file_get_path)(file);
            if !path.is_null() {
                let bytes = CStr::from_ptr(path).to_bytes().to_vec();
                (s.api.gtk.g_free)(path.cast());
                s.open_path(PathBuf::from(OsString::from_vec(bytes)));
            } else {
                s.status("Можно открывать только локальные файлы.");
            }
            (s.api.gtk.g_object_unref)(file);
        }
    }
    (s.api.gtk.gtk_native_dialog_destroy)(dialog);
    (s.api.gtk.g_object_unref)(dialog);
}
// GdkFileList owns this GSList. Only the first local file is opened.
#[repr(C)]
struct GSList {
    data: Ptr,
    next: *mut GSList,
}
unsafe extern "C" fn on_drop(_: Ptr, value: Ptr, _: f64, _: f64, data: Ptr) -> c_int {
    let s = &mut *(data as *mut State);
    if value.is_null() {
        return 0;
    }
    let list = (s.api.gtk.g_value_get_boxed)(value);
    if list.is_null() {
        return 0;
    }
    let files = (s.api.gtk.gdk_file_list_get_files)(list) as *mut GSList;
    if files.is_null() || (*files).data.is_null() {
        return 0;
    }
    let path = (s.api.gtk.g_file_get_path)((*files).data);
    if path.is_null() {
        s.status("Можно открывать только локальные файлы.");
        return 0;
    }
    let bytes = CStr::from_ptr(path).to_bytes().to_vec();
    (s.api.gtk.g_free)(path.cast());
    s.open_path(PathBuf::from(OsString::from_vec(bytes)));
    1
}
unsafe extern "C" fn on_pause(_: Ptr, data: Ptr) {
    if !(*(data as *mut State)).has_media && (*(data as *mut State)).pending.is_none() {
        on_open_button(null_mut(), data);
    } else {
        (*(data as *mut State)).toggle_pause();
    }
}
unsafe extern "C" fn on_back(_: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    if s.has_media {
        s.command(&["seek", "-5", "relative"]);
    }
}
unsafe extern "C" fn on_forward(_: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    if s.has_media {
        s.command(&["seek", "5", "relative"]);
    }
}
unsafe extern "C" fn on_fullscreen(_: Ptr, data: Ptr) {
    (*(data as *mut State)).toggle_fullscreen();
}
unsafe extern "C" fn on_mute(_: Ptr, data: Ptr) {
    (*(data as *mut State)).command(&["cycle", "mute"]);
}
unsafe extern "C" fn on_seek(range: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    if !s.seek_updating && s.has_media && s.duration > 0.0 {
        let pos =
            ((s.api.gtk.gtk_range_get_value)(range) / 1000.0 * s.duration).clamp(0.0, s.duration);
        s.seek_hold_until = Some(Instant::now() + Duration::from_millis(700));
        s.deferred_time = None;
        (s.api.gtk.gtk_label_set_text)(s.elapsed, c(&time_text(pos)).as_ptr());
        s.command(&["seek", &format!("{pos:.3}"), "absolute+exact"]);
    }
}
unsafe extern "C" fn on_audio_track(combo: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    let index = (s.api.gtk.gtk_combo_box_get_active)(combo);
    if index == 0 {
        s.command(&["set", "aid", "no"]);
    } else if index > 0 {
        if let Some(id) = usize::try_from(index - 1)
            .ok()
            .and_then(|i| s.audio_ids.get(i))
            .copied()
        {
            s.command(&["set", "aid", &id.to_string()]);
        }
    }
}
unsafe extern "C" fn on_subtitle_track(combo: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    let index = (s.api.gtk.gtk_combo_box_get_active)(combo);
    if index == 0 {
        s.command(&["set", "sid", "no"]);
    } else if let Some(id) = usize::try_from(index - 1)
        .ok()
        .and_then(|i| s.subtitle_ids.get(i))
        .copied()
    {
        s.command(&["set", "sid", &id.to_string()]);
    }
}
unsafe extern "C" fn on_open_subtitles(_: Ptr, data: Ptr) {
    let (dialog, show) = {
        let s = &mut *(data as *mut State);
        if !s.media_loaded || s.subtitle_dialog_generation.is_some() {
            return;
        }
        let dialog = (s.api.gtk.gtk_file_chooser_native_new)(
            c"Открыть субтитры".as_ptr(),
            s.window,
            0,
            c"Открыть".as_ptr(),
            c"Отмена".as_ptr(),
        );
        if dialog.is_null() {
            s.status("Не удалось открыть диалог субтитров.");
            return;
        }
        s.subtitle_dialog_generation = Some(s.media_generation);
        s.subtitle_dialog = dialog;
        (s.api.gtk.gtk_widget_set_sensitive)(s.subtitle_button, 0);
        s.api
            .connect(dialog, "response", on_subtitle_response as *const (), data);
        (dialog, s.api.gtk.gtk_native_dialog_show)
    };
    show(dialog);
}
unsafe extern "C" fn on_subtitle_response(dialog: Ptr, response: c_int, data: Ptr) {
    let s = &mut *(data as *mut State);
    if s.subtitle_dialog != dialog {
        return;
    }
    s.subtitle_dialog = null_mut();
    let generation = s.subtitle_dialog_generation.take();
    if s.media_loaded {
        (s.api.gtk.gtk_widget_set_sensitive)(s.subtitle_button, 1);
    }
    if response == -3 && generation == Some(s.media_generation) && s.media_loaded {
        let file = (s.api.gtk.gtk_file_chooser_get_file)(dialog);
        if !file.is_null() {
            let path = (s.api.gtk.g_file_get_path)(file);
            if !path.is_null() {
                let bytes = CStr::from_ptr(path).to_bytes().to_vec();
                (s.api.gtk.g_free)(path.cast());
                let file_path = PathBuf::from(OsString::from_vec(bytes));
                if file_path.is_file() {
                    s.command_bytes(&[b"sub-add", file_path.as_os_str().as_bytes(), b"select"]);
                } else {
                    s.status("Файл субтитров не найден или недоступен.");
                }
            } else {
                s.status("Можно открывать только локальные файлы субтитров.");
            }
            (s.api.gtk.g_object_unref)(file);
        }
    } else if response == -3 && generation != Some(s.media_generation) {
        s.status("Файл сменился: выберите субтитры заново.");
    }
    (s.api.gtk.gtk_native_dialog_destroy)(dialog);
    (s.api.gtk.g_object_unref)(dialog);
}
unsafe extern "C" fn on_speed(combo: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    const SPEEDS: [&str; 6] = ["0.5", "0.75", "1", "1.25", "1.5", "2"];
    let index = (s.api.gtk.gtk_combo_box_get_active)(combo);
    if let Some(value) = usize::try_from(index).ok().and_then(|i| SPEEDS.get(i)) {
        s.command(&["set", "speed", value]);
    }
}
unsafe extern "C" fn on_volume(range: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    if !s.volume_updating {
        let volume = (s.api.gtk.gtk_range_get_value)(range);
        s.command(&["set", "volume", &format!("{volume:.0}")]);
    }
}
unsafe extern "C" fn on_key(_: Ptr, key: c_uint, _: c_uint, modifiers: c_uint, data: Ptr) -> c_int {
    if key == 0x20
        && !(*(data as *mut State)).has_media
        && (*(data as *mut State)).pending.is_none()
    {
        on_open_button(null_mut(), data);
        return 1;
    }
    if (key == 0x6f || key == 0x4f) && modifiers & 4 != 0 {
        on_open_button(null_mut(), data);
        return 1;
    }
    let s = &mut *(data as *mut State);
    match key {
        0x20 => s.toggle_pause(),
        0xff51 if s.has_media => s.command(&["seek", "-5", "relative"]),
        0xff53 if s.has_media => s.command(&["seek", "5", "relative"]),
        0x2e if s.has_media => s.command(&["frame-step"]),
        0x2c if s.has_media => s.command(&["frame-back-step"]),
        0xff52 => s.command(&["add", "volume", "5"]),
        0xff54 => s.command(&["add", "volume", "-5"]),
        0x66 | 0x46 => s.toggle_fullscreen(),
        0xff1b if s.fullscreen => s.toggle_fullscreen(),
        0x6d | 0x4d => s.command(&["cycle", "mute"]),
        _ => return 0,
    }
    1
}

unsafe fn widget_button(s: &State, text: &str, tip: &str, callback: *const (), data: Ptr) -> Ptr {
    let button = (s.api.gtk.gtk_button_new_with_label)(c(text).as_ptr());
    (s.api.gtk.gtk_widget_set_tooltip_text)(button, c(tip).as_ptr());
    s.api.connect(button, "clicked", callback, data);
    button
}

unsafe fn create_window(data: Ptr) {
    let s = &mut *(data as *mut State);
    if !s.window.is_null() {
        return;
    }
    let g = &s.api.gtk;
    let settings = (g.gtk_settings_get_default)();
    if !settings.is_null() {
        (g.g_object_set)(
            settings,
            c"gtk-application-prefer-dark-theme".as_ptr(),
            1 as c_int,
            c"gtk-primary-button-warps-slider".as_ptr(),
            1 as c_int,
            ptr::null::<c_char>(),
        );
    }
    s.window = (g.gtk_application_window_new)(s.app);
    (g.gtk_window_set_title)(s.window, c"NexoraPlay".as_ptr());
    (g.gtk_window_set_icon_name)(s.window, c(APP_ID).as_ptr());
    (g.gtk_window_set_default_size)(s.window, 1050, 700);
    (g.gtk_widget_set_size_request)(s.window, 760, 420);
    s.api
        .connect(s.window, "close-request", on_close as *const (), data);

    let root = (g.gtk_box_new)(1, 10); // vertical
    (g.gtk_widget_set_margin_top)(root, 12);
    (g.gtk_widget_set_margin_bottom)(root, 12);
    (g.gtk_widget_set_margin_start)(root, 14);
    (g.gtk_widget_set_margin_end)(root, 14);
    (g.gtk_window_set_child)(s.window, root);

    let header = (g.gtk_box_new)(0, 12);
    let brand = (g.gtk_label_new)(c"NEXORA / PLAY".as_ptr());
    (g.gtk_box_append)(header, brand);
    s.title = (g.gtk_label_new)(c"Откройте файл или перетащите его в окно".as_ptr());
    (g.gtk_widget_set_hexpand)(s.title, 1);
    (g.gtk_label_set_xalign)(s.title, 0.0);
    (g.gtk_label_set_ellipsize)(s.title, 3); // PANGO_ELLIPSIZE_END
    (g.gtk_label_set_max_width_chars)(s.title, 45);
    (g.gtk_box_append)(header, s.title);
    let open = widget_button(
        s,
        "Открыть файл",
        "Открыть локальный файл (Ctrl+O)",
        on_open_button as *const (),
        data,
    );
    (g.gtk_box_append)(header, open);
    (g.gtk_box_append)(root, header);

    s.area = (g.gtk_gl_area_new)();
    (g.gtk_widget_set_hexpand)(s.area, 1);
    (g.gtk_widget_set_vexpand)(s.area, 1);
    (g.gtk_widget_set_size_request)(s.area, 320, 180);
    // GTK4 may rotate the texture backing a snapshot. Redraw the last mpv
    // frame on every snapshot, not only when a new video frame arrives.
    (g.gtk_gl_area_set_auto_render)(s.area, 1);
    s.api
        .connect(s.area, "realize", on_realize as *const (), data);
    s.api
        .connect(s.area, "unrealize", on_unrealize as *const (), data);
    s.api
        .connect(s.area, "render", on_render as *const (), data);
    (g.gtk_box_append)(root, s.area);

    let timeline = (g.gtk_box_new)(0, 8);
    s.elapsed = (g.gtk_label_new)(c"0:00".as_ptr());
    (g.gtk_box_append)(timeline, s.elapsed);
    s.seek = (g.gtk_scale_new_with_range)(0, 0.0, 1000.0, 1.0);
    (g.gtk_scale_set_draw_value)(s.seek, 0);
    (g.gtk_widget_set_hexpand)(s.seek, 1);
    (g.gtk_widget_set_sensitive)(s.seek, 0);
    (g.gtk_widget_set_tooltip_text)(s.seek, c"Переход к нужному моменту".as_ptr());
    s.seek_handler = s
        .api
        .connect(s.seek, "value-changed", on_seek as *const (), data);
    (g.gtk_box_append)(timeline, s.seek);
    s.total = (g.gtk_label_new)(c"0:00".as_ptr());
    (g.gtk_box_append)(timeline, s.total);
    (g.gtk_box_append)(root, timeline);

    let controls = (g.gtk_box_new)(0, 8);
    let back = widget_button(
        s,
        "−5 с",
        "Назад на 5 секунд (←)",
        on_back as *const (),
        data,
    );
    (g.gtk_box_append)(controls, back);
    s.pause_button = widget_button(
        s,
        "Воспроизвести",
        "Воспроизведение и пауза (Пробел)",
        on_pause as *const (),
        data,
    );
    (g.gtk_box_append)(controls, s.pause_button);
    let forward = widget_button(
        s,
        "+5 с",
        "Вперёд на 5 секунд (→)",
        on_forward as *const (),
        data,
    );
    (g.gtk_box_append)(controls, forward);
    s.mute_button = widget_button(
        s,
        "Звук",
        "Включить или отключить звук (M)",
        on_mute as *const (),
        data,
    );
    (g.gtk_box_append)(controls, s.mute_button);
    s.volume = (g.gtk_scale_new_with_range)(0, 0.0, 100.0, 1.0);
    (g.gtk_scale_set_draw_value)(s.volume, 0);
    (g.gtk_widget_set_size_request)(s.volume, 120, -1);
    (g.gtk_widget_set_hexpand)(s.volume, 1);
    (g.gtk_widget_set_tooltip_text)(s.volume, c"Громкость (↑ / ↓)".as_ptr());
    (g.gtk_range_set_value)(s.volume, 100.0);
    s.volume_handler = s
        .api
        .connect(s.volume, "value-changed", on_volume as *const (), data);
    (g.gtk_box_append)(controls, s.volume);
    let speed = (g.gtk_combo_box_text_new)();
    for label in ["0,5×", "0,75×", "1×", "1,25×", "1,5×", "2×"] {
        (g.gtk_combo_box_text_append_text)(speed, c(label).as_ptr());
    }
    (g.gtk_combo_box_set_active)(speed, 2);
    (g.gtk_widget_set_tooltip_text)(speed, c"Скорость воспроизведения".as_ptr());
    s.api.connect(speed, "changed", on_speed as *const (), data);
    (g.gtk_box_append)(controls, speed);
    let full = widget_button(
        s,
        "Полный экран",
        "Полный экран (F), выход (Esc)",
        on_fullscreen as *const (),
        data,
    );
    (g.gtk_box_append)(controls, full);
    (g.gtk_box_append)(root, controls);

    let tracks = (g.gtk_box_new)(0, 8);
    (g.gtk_box_append)(tracks, (g.gtk_label_new)(c"Аудио".as_ptr()));
    s.audio_combo = (g.gtk_combo_box_text_new)();
    (g.gtk_widget_set_hexpand)(s.audio_combo, 1);
    (g.gtk_widget_set_tooltip_text)(s.audio_combo, c"Звуковая дорожка".as_ptr());
    s.audio_handler = s
        .api
        .connect(s.audio_combo, "changed", on_audio_track as *const (), data);
    (g.gtk_box_append)(tracks, s.audio_combo);
    (g.gtk_box_append)(tracks, (g.gtk_label_new)(c"Субтитры".as_ptr()));
    s.subtitle_combo = (g.gtk_combo_box_text_new)();
    (g.gtk_widget_set_hexpand)(s.subtitle_combo, 1);
    (g.gtk_widget_set_tooltip_text)(s.subtitle_combo, c"Дорожка субтитров".as_ptr());
    s.subtitle_handler = s.api.connect(
        s.subtitle_combo,
        "changed",
        on_subtitle_track as *const (),
        data,
    );
    (g.gtk_box_append)(tracks, s.subtitle_combo);
    s.subtitle_button = widget_button(
        s,
        "Открыть субтитры",
        "Выбрать внешний файл субтитров",
        on_open_subtitles as *const (),
        data,
    );
    (g.gtk_box_append)(tracks, s.subtitle_button);
    (g.gtk_box_append)(root, tracks);

    s.status = (g.gtk_label_new)(
        c"Пробел — пауза · ← / → — перемотка · ↑ / ↓ — громкость · F / Esc — экран · , / . — кадр"
            .as_ptr(),
    );
    (g.gtk_label_set_xalign)(s.status, 0.0);
    (g.gtk_box_append)(root, s.status);
    let keyboard = (g.gtk_event_controller_key_new)();
    s.api
        .connect(keyboard, "key-pressed", on_key as *const (), data);
    (g.gtk_widget_add_controller)(s.window, keyboard);
    let drop_target = (g.gtk_drop_target_new)((g.gdk_file_list_get_type)(), 1); // GDK_ACTION_COPY
    s.api
        .connect(drop_target, "drop", on_drop as *const (), data);
    (g.gtk_widget_add_controller)(s.window, drop_target);
    s.timer = (g.g_timeout_add)(16, Some(on_timer), data);
    s.clear_tracks();
}

unsafe extern "C" fn on_activate(app: Ptr, data: Ptr) {
    (*(data as *mut State)).app = app;
    create_window(data);
    // Avoid holding a Rust reference while GTK emits synchronous realize signals.
    let window = (*(data as *mut State)).window;
    let present = (*(data as *mut State)).api.gtk.gtk_window_present;
    present(window);
}
unsafe extern "C" fn on_application_open(
    app: Ptr,
    files: *mut Ptr,
    count: c_int,
    _: *const c_char,
    data: Ptr,
) {
    on_activate(app, data);
    if count <= 0 || files.is_null() {
        return;
    }
    let s = &mut *(data as *mut State);
    let path = (s.api.gtk.g_file_get_path)(*files);
    if path.is_null() {
        s.status("Можно открывать только локальные файлы.");
        return;
    }
    let bytes = CStr::from_ptr(path).to_bytes().to_vec();
    (s.api.gtk.g_free)(path.cast());
    s.open_path(PathBuf::from(OsString::from_vec(bytes)));
}

fn startup_error(message: &str) {
    eprintln!("NexoraPlay: {message}");
    if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        // KDE's native error dialog when a required shared library is missing.
        let _ = std::process::Command::new("kdialog")
            .arg("--error")
            .arg(message)
            .status();
    }
}

fn main() {
    if std::env::args_os().any(|a| a == "--version") {
        println!("NexoraPlay {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    unsafe {
        let api = match Api::load() {
            Ok(api) => api,
            Err(error) => {
                startup_error(&error);
                std::process::exit(1);
            }
        };
        // libmpv parses numeric command arguments with the C locale. GTK's
        // default initialization changes LC_ALL, including LC_NUMERIC.
        // Configure all other categories from the user's environment first,
        // before creating libmpv or any of its threads.
        extern "C" {
            fn setlocale(category: c_int, locale: *const c_char) -> *mut c_char;
        }
        const LC_NUMERIC: c_int = 1;
        const LC_ALL: c_int = 6; // Linux libc
        (api.gtk.gtk_disable_setlocale)();
        if setlocale(LC_ALL, c"".as_ptr()).is_null() {
            eprintln!("NexoraPlay: системная локаль недоступна; используется локаль по умолчанию");
        }
        if setlocale(LC_NUMERIC, c"C".as_ptr()).is_null() {
            startup_error("Не удалось установить числовую локаль C, необходимую libmpv.");
            std::process::exit(1);
        }
        let mut state = match State::create(api) {
            Ok(state) => state,
            Err(error) => {
                startup_error(&error);
                std::process::exit(1);
            }
        };
        let app = (state.api.gtk.gtk_application_new)(c(APP_ID).as_ptr(), FLAG_HANDLES_OPEN);
        if app.is_null() {
            startup_error("Не удалось создать приложение GTK4.");
            state.shutdown();
            std::process::exit(1);
        }
        state.app = app;
        let data = (&mut *state as *mut State).cast();
        state
            .api
            .connect(app, "activate", on_activate as *const (), data);
        state
            .api
            .connect(app, "open", on_application_open as *const (), data);
        let args: Vec<CString> = std::env::args_os()
            .map(|s| CString::new(s.as_os_str().as_bytes()).expect("OS аргумент без NUL"))
            .collect();
        let mut argv: Vec<*mut c_char> = args.iter().map(|s| s.as_ptr() as *mut c_char).collect();
        argv.push(null_mut());
        let result = (state.api.gtk.g_application_run)(app, args.len() as c_int, argv.as_mut_ptr());
        if state.timer != 0 {
            (state.api.gtk.g_source_remove)(state.timer);
            state.timer = 0;
        }
        if !state.render.is_null() {
            state.cleanup_render();
        }
        state.shutdown();
        (state.api.gtk.g_object_unref)(app);
        std::process::exit(result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_logs_include_arguments_but_redact_paths() {
        assert_eq!(
            command_description(&[b"seek", b"45.000", b"absolute+exact"]),
            "seek 45.000 absolute+exact"
        );
        assert_eq!(
            command_description(&[b"loadfile", b"/private/movie.mkv", b"replace"]),
            "loadfile <файл> replace"
        );
        assert_eq!(
            command_description(&[b"sub-add", b"/private/sub.srt", b"select"]),
            "sub-add <файл> select"
        );
    }
    #[test]
    fn time_display() {
        assert_eq!(time_text(0.0), "0:00");
        assert_eq!(time_text(61.9), "1:01");
        assert_eq!(time_text(3601.0), "1:00:01");
        assert_eq!(time_text(f64::NAN), "0:00");
        assert_eq!(time_text(-1.0), "0:00");
    }
    #[test]
    fn c_strings_do_not_panic_on_nul() {
        assert_eq!(c("a\0b").to_str().unwrap(), "a�b");
    }
    #[test]
    fn mpv_abi_layout() {
        assert_eq!(std::mem::size_of::<RenderParam>(), 16);
        assert_eq!(std::mem::size_of::<GlFbo>(), 16);
        assert_eq!(std::mem::size_of::<ffi::MpvEvent>(), 24);
    }
    #[test]
    fn copies_mpv_property_without_retaining_ffi_memory() {
        let mut duration = 42.5f64;
        let mut prop = MpvProperty {
            name: c"duration".as_ptr(),
            format: FORMAT_DOUBLE,
            data: (&mut duration as *mut f64).cast(),
        };
        let event = ffi::MpvEvent {
            id: EVENT_PROPERTY_CHANGE,
            error: 0,
            reply_userdata: 0,
            data: (&mut prop as *mut MpvProperty).cast(),
        };
        let copied = unsafe { copy_event(&event) };
        duration = 99.0;
        assert_eq!(duration, 99.0);
        assert!(
            matches!(copied, Some(PlayerEvent::Property { name: PropertyName::Duration, value: PropertyValue::Double(Some(value)) }) if value == 42.5)
        );
    }
    #[test]
    fn local_path_keeps_non_utf8_bytes() {
        let p = PathBuf::from(OsString::from_vec(vec![b'/', b't', 0xff]));
        assert_eq!(p.as_os_str().as_bytes(), &[b'/', b't', 0xff]);
    }
}
