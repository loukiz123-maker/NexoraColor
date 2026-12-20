mod gtk;
use gtk::{Gtk, Ptr};
use nexoracolor::{
    library::{self, Entry},
    lut::Lut,
    png, Adjustments, Image,
};
use std::ffi::{c_char, c_int, CStr, CString, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::ptr::{self, null_mut};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const APP_ID: &str = "io.github.loukiz123_maker.NexoraColor";
fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "�")).unwrap()
}
#[derive(Clone, Copy)]
enum Dialog {
    Image,
    Lut,
    Save,
}
enum Work {
    Loaded(Result<(PathBuf, Image), String>),
    Preview(u64, Image),
    Saved(Result<PathBuf, String>),
}
struct State {
    g: Gtk,
    app: Ptr,
    window: Ptr,
    status: Ptr,
    before: Ptr,
    after: Ptr,
    title: Ptr,
    brightness: Ptr,
    contrast: Ptr,
    saturation: Ptr,
    intensity: Ptr,
    search: Ptr,
    combo: Ptr,
    combo_handler: usize,
    favorite: Ptr,
    save_button: Ptr,
    dialog: Ptr,
    dialog_kind: Option<Dialog>,
    timer: u32,
    closed: bool,
    config: Option<PathBuf>,
    entries: Vec<Entry>,
    visible: Vec<usize>,
    selected: Option<usize>,
    lut: Option<Arc<Lut>>,
    source: Option<Arc<Image>>,
    preview: Option<Arc<Image>>,
    source_path: Option<PathBuf>,
    adjustments: Adjustments,
    generation: u64,
    dirty: bool,
    last_change: Instant,
    working: bool,
    loading: bool,
    saving: bool,
    tx: mpsc::Sender<Work>,
    rx: mpsc::Receiver<Work>,
}
impl State {
    unsafe fn status(&self, s: &str) {
        eprintln!("NexoraColor: {s}");
        if !self.status.is_null() {
            (self.g.gtk_label_set_text)(self.status, c(s).as_ptr());
        }
    }
    unsafe fn picture(&self, widget: Ptr, image: &Image) {
        let bytes = (self.g.g_bytes_new)(image.rgba.as_ptr().cast(), image.rgba.len());
        if bytes.is_null() {
            self.status("Недостаточно памяти для предпросмотра.");
            return;
        }
        // GDK_MEMORY_R8G8B8A8 (non-premultiplied), stride = four bytes per pixel.
        let texture = (self.g.gdk_memory_texture_new)(
            image.width as c_int,
            image.height as c_int,
            5,
            bytes,
            image.width as usize * 4,
        );
        (self.g.g_bytes_unref)(bytes);
        if texture.is_null() {
            self.status("Не удалось создать текстуру изображения.");
            return;
        }
        (self.g.gtk_picture_set_paintable)(widget, texture);
        (self.g.g_object_unref)(texture);
    }
    unsafe fn open_image(&mut self, path: PathBuf) {
        if self.loading {
            self.status("Дождитесь открытия изображения.");
            return;
        }
        self.loading = true;
        self.status("Открытие PNG…");
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = png::load(&path).map(|image| (path, image));
            let _ = tx.send(Work::Loaded(result));
        });
    }
    unsafe fn start_save(&mut self, path: PathBuf) {
        if self.saving {
            self.status("Сохранение уже выполняется.");
            return;
        }
        let Some(image) = self.source.clone() else {
            self.status("Сначала откройте изображение.");
            return;
        };
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            self.status("Результат сохраняется только в новый файл .png.");
            return;
        }
        self.saving = true;
        (self.g.gtk_widget_set_sensitive)(self.save_button, 0);
        self.status("Сохранение PNG в отдельный файл…");
        let a = self.adjustments;
        let lut = self.lut.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let out = image.adjusted(a, lut.as_deref());
            let result = png::save_new(&path, &out).map(|_| path);
            let _ = tx.send(Work::Saved(result));
        });
    }
    fn mark_dirty(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.dirty = true;
        self.last_change = Instant::now();
    }
    unsafe fn poll(&mut self) {
        for _ in 0..16 {
            let Ok(work) = self.rx.try_recv() else { break };
            match work {
                Work::Loaded(result) => {
                    self.loading = false;
                    match result {
                        Ok((path, image)) => {
                            let preview = Arc::new(image.preview(1100));
                            self.source = Some(Arc::new(image));
                            self.preview = Some(preview.clone());
                            self.source_path = Some(path.clone());
                            self.picture(self.before, &preview);
                            self.picture(self.after, &preview);
                            (self.g.gtk_widget_set_sensitive)(self.save_button, 1);
                            let name = path
                                .file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy();
                            (self.g.gtk_label_set_text)(self.title, c(&name).as_ptr());
                            self.mark_dirty();
                            self.status("PNG открыт. Слева — оригинал; справа — обработка.");
                        }
                        Err(e) => self.status(&e),
                    }
                }
                Work::Preview(gen, image) => {
                    self.working = false;
                    if gen == self.generation {
                        self.picture(self.after, &image);
                        self.dirty = false;
                        self.status("Предпросмотр обновлён.");
                    }
                }
                Work::Saved(result) => {
                    self.saving = false;
                    (self.g.gtk_widget_set_sensitive)(
                        self.save_button,
                        self.source.is_some() as c_int,
                    );
                    match result {
                        Ok(_) => {
                            self.status("Результат сохранён в новый PNG. Исходник не изменён.")
                        }
                        Err(e) => self.status(&e),
                    }
                }
            }
        }
        if self.dirty && !self.working && self.last_change.elapsed() >= Duration::from_millis(100) {
            if let Some(image) = self.preview.clone() {
                let tx = self.tx.clone();
                let lut = self.lut.clone();
                let a = self.adjustments;
                let generation = self.generation;
                self.working = true;
                std::thread::spawn(move || {
                    let result = image.adjusted(a, lut.as_deref());
                    let _ = tx.send(Work::Preview(generation, result));
                });
            }
        }
    }
    unsafe fn refresh_library(&mut self) {
        let q = (self.g.gtk_editable_get_text)(self.search);
        let query = if q.is_null() {
            String::new()
        } else {
            CStr::from_ptr(q).to_string_lossy().to_lowercase()
        };
        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.path
                    .file_name()
                    .unwrap_or(e.path.as_os_str())
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&query)
            })
            .map(|(i, _)| i)
            .collect();
        (self.g.g_signal_handler_block)(self.combo, self.combo_handler);
        (self.g.gtk_combo_box_text_remove_all)(self.combo);
        (self.g.gtk_combo_box_text_append_text)(self.combo, c"Без LUT".as_ptr());
        let mut active = if self.selected.is_none() { 0 } else { -1 };
        for (pos, index) in self.visible.iter().enumerate() {
            let e = &self.entries[*index];
            let name = e
                .path
                .file_name()
                .unwrap_or(e.path.as_os_str())
                .to_string_lossy();
            let label = format!("{}{}", if e.favorite { "★ " } else { "" }, name);
            (self.g.gtk_combo_box_text_append_text)(self.combo, c(&label).as_ptr());
            if self.selected == Some(*index) {
                active = pos as c_int + 1;
            }
        }
        (self.g.gtk_combo_box_set_active)(self.combo, active);
        (self.g.g_signal_handler_unblock)(self.combo, self.combo_handler);
        self.update_favorite();
    }
    unsafe fn update_favorite(&self) {
        let selected = self.selected.and_then(|i| self.entries.get(i));
        (self.g.gtk_widget_set_sensitive)(self.favorite, selected.is_some() as c_int);
        (self.g.gtk_button_set_label)(
            self.favorite,
            c(if selected.is_some_and(|e| e.favorite) {
                "★ В избранном"
            } else {
                "☆ В избранное"
            })
            .as_ptr(),
        );
    }
    unsafe fn save_library(&self) -> bool {
        match &self.config {
            Some(p) => match library::save(p, &self.entries) {
                Ok(()) => true,
                Err(e) => {
                    self.status(&e);
                    false
                }
            },
            None => {
                self.status("Не задан HOME: список LUT не сохранён.");
                false
            }
        }
    }
    unsafe fn import_lut(&mut self, path: PathBuf) {
        if !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("cube"))
        {
            self.status("Выберите LUT с расширением .cube.");
            return;
        }
        let path = match path.canonicalize() {
            Ok(p) => p,
            Err(e) => {
                self.status(&format!("LUT недоступен: {e}"));
                return;
            }
        };
        let lut = match Lut::from_file(&path) {
            Ok(l) => l,
            Err(e) => {
                self.status(&format!("Неверный .cube: {e}"));
                return;
            }
        };
        let index = if let Some(i) = self.entries.iter().position(|e| e.path == path) {
            i
        } else {
            if self.entries.len() >= 1000 {
                self.status("Достигнут предел 1000 LUT.");
                return;
            }
            self.entries.push(Entry {
                path,
                favorite: false,
            });
            self.entries.len() - 1
        };
        self.selected = Some(index);
        self.lut = Some(Arc::new(lut));
        self.refresh_library();
        self.mark_dirty();
        if self.save_library() {
            self.status("LUT проверен и добавлен в список. Исходный файл сохранён на месте.");
        }
    }
}
unsafe extern "C" fn on_timer(data: Ptr) -> c_int {
    let s = &mut *(data as *mut State);
    if s.closed {
        return 0;
    }
    s.poll();
    1
}
unsafe extern "C" fn on_close(_: Ptr, data: Ptr) -> c_int {
    if (*(data as *mut State)).saving {
        (*(data as *mut State)).status("Дождитесь завершения сохранения PNG.");
        return 1;
    }
    let (dialog, destroy, unref) = {
        let s = &mut *(data as *mut State);
        s.closed = true;
        if s.timer != 0 {
            (s.g.g_source_remove)(s.timer);
            s.timer = 0;
        }
        let d = std::mem::replace(&mut s.dialog, null_mut());
        (d, s.g.gtk_native_dialog_destroy, s.g.g_object_unref)
    };
    if !dialog.is_null() {
        destroy(dialog);
        unref(dialog);
    }
    0
}
unsafe fn show_dialog(data: Ptr, kind: Dialog) {
    let (dialog, show) = {
        let s = &mut *(data as *mut State);
        if !s.dialog.is_null() || s.closed {
            return;
        }
        if matches!(kind, Dialog::Save) && s.source.is_none() {
            s.status("Сначала откройте PNG.");
            return;
        }
        let (title, action, accept) = match kind {
            Dialog::Image => ("Открыть изображение PNG", 0, "Открыть"),
            Dialog::Lut => ("Импортировать LUT .cube", 0, "Импортировать"),
            Dialog::Save => ("Сохранить новый PNG", 1, "Сохранить"),
        };
        let d = (s.g.gtk_file_chooser_native_new)(
            c(title).as_ptr(),
            s.window,
            action,
            c(accept).as_ptr(),
            c"Отмена".as_ptr(),
        );
        if d.is_null() {
            s.status("Не удалось открыть диалог выбора файла.");
            return;
        }
        if matches!(kind, Dialog::Save) {
            (s.g.gtk_file_chooser_set_current_name)(d, c"nexoracolor-result.png".as_ptr());
        }
        s.dialog = d;
        s.dialog_kind = Some(kind);
        s.g.connect(d, "response", on_dialog as *const (), data);
        (d, s.g.gtk_native_dialog_show)
    };
    show(dialog);
}
unsafe extern "C" fn on_dialog(d: Ptr, response: c_int, data: Ptr) {
    let s = &mut *(data as *mut State);
    if s.dialog != d {
        return;
    }
    s.dialog = null_mut();
    let kind = s.dialog_kind.take();
    if response == -3 && !s.closed {
        let f = (s.g.gtk_file_chooser_get_file)(d);
        if !f.is_null() {
            let raw = (s.g.g_file_get_path)(f);
            if raw.is_null() {
                s.status("Поддерживаются только локальные файлы.");
            } else {
                let p = PathBuf::from(OsString::from_vec(CStr::from_ptr(raw).to_bytes().to_vec()));
                (s.g.g_free)(raw.cast());
                match kind {
                    Some(Dialog::Image) => s.open_image(p),
                    Some(Dialog::Lut) => s.import_lut(p),
                    Some(Dialog::Save) => s.start_save(p),
                    None => {}
                }
            }
            (s.g.g_object_unref)(f);
        }
    }
    (s.g.gtk_native_dialog_destroy)(d);
    (s.g.g_object_unref)(d);
}
unsafe extern "C" fn on_open(_: Ptr, data: Ptr) {
    show_dialog(data, Dialog::Image)
}
unsafe extern "C" fn on_import(_: Ptr, data: Ptr) {
    show_dialog(data, Dialog::Lut)
}
unsafe extern "C" fn on_save(_: Ptr, data: Ptr) {
    show_dialog(data, Dialog::Save)
}
unsafe extern "C" fn on_adjust(_: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    s.adjustments = Adjustments {
        brightness: (s.g.gtk_range_get_value)(s.brightness) as f32 / 100.,
        contrast: (s.g.gtk_range_get_value)(s.contrast) as f32 / 100.,
        saturation: (s.g.gtk_range_get_value)(s.saturation) as f32 / 100.,
        intensity: (s.g.gtk_range_get_value)(s.intensity) as f32 / 100.,
    };
    s.mark_dirty();
}
unsafe extern "C" fn on_search(_: Ptr, data: Ptr) {
    (*(data as *mut State)).refresh_library();
}
unsafe extern "C" fn on_combo(combo: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    let active = (s.g.gtk_combo_box_get_active)(combo);
    if active == 0 {
        s.selected = None;
        s.lut = None;
        s.update_favorite();
        s.mark_dirty();
        return;
    }
    if active < 1 {
        return;
    }
    let Some(i) = s.visible.get((active - 1) as usize).copied() else {
        return;
    };
    match Lut::from_file(&s.entries[i].path) {
        Ok(lut) => {
            s.selected = Some(i);
            s.lut = Some(Arc::new(lut));
            s.update_favorite();
            s.mark_dirty();
            s.status("LUT выбран.");
        }
        Err(e) => {
            s.status(&format!("Не удалось открыть LUT: {e}"));
            s.refresh_library();
        }
    }
}
unsafe extern "C" fn on_favorite(_: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    if let Some(i) = s.selected {
        if let Some(e) = s.entries.get_mut(i) {
            e.favorite = !e.favorite;
        }
        s.refresh_library();
        if s.save_library() {
            s.status("Избранное обновлено.");
        }
    }
}
unsafe fn button(s: &State, label: &str, cb: *const (), data: Ptr) -> Ptr {
    let b = (s.g.gtk_button_new_with_label)(c(label).as_ptr());
    s.g.connect(b, "clicked", cb, data);
    b
}
unsafe fn labeled_scale(s: &State, parent: Ptr, name: &str, min: f64, max: f64, value: f64) -> Ptr {
    let row = (s.g.gtk_box_new)(0, 8);
    let label = (s.g.gtk_label_new)(c(name).as_ptr());
    (s.g.gtk_widget_set_size_request)(label, 105, -1);
    (s.g.gtk_label_set_xalign)(label, 0.0);
    (s.g.gtk_box_append)(row, label);
    let scale = (s.g.gtk_scale_new_with_range)(0, min, max, 1.0);
    (s.g.gtk_scale_set_draw_value)(scale, 1);
    (s.g.gtk_widget_set_hexpand)(scale, 1);
    (s.g.gtk_range_set_value)(scale, value);
    (s.g.gtk_box_append)(row, scale);
    (s.g.gtk_box_append)(parent, row);
    scale
}
unsafe fn create_window(data: Ptr) {
    let s = &mut *(data as *mut State);
    if !s.window.is_null() {
        return;
    }
    let g = &s.g;
    s.window = (g.gtk_application_window_new)(s.app);
    (g.gtk_window_set_title)(s.window, c"NexoraColor".as_ptr());
    (g.gtk_window_set_icon_name)(s.window, c(APP_ID).as_ptr());
    (g.gtk_window_set_default_size)(s.window, 1180, 780);
    (g.gtk_widget_set_size_request)(s.window, 780, 500);
    s.g.connect(s.window, "close-request", on_close as *const (), data);
    let root = (g.gtk_box_new)(1, 10);
    for set in [
        g.gtk_widget_set_margin_top,
        g.gtk_widget_set_margin_bottom,
        g.gtk_widget_set_margin_start,
        g.gtk_widget_set_margin_end,
    ] {
        set(root, 12);
    }
    (g.gtk_window_set_child)(s.window, root);
    let header = (g.gtk_box_new)(0, 8);
    (g.gtk_box_append)(header, (g.gtk_label_new)(c"NEXORA / COLOR".as_ptr()));
    s.title = (g.gtk_label_new)(c"Откройте изображение PNG".as_ptr());
    (g.gtk_widget_set_hexpand)(s.title, 1);
    (g.gtk_label_set_xalign)(s.title, 0.0);
    (g.gtk_label_set_ellipsize)(s.title, 3);
    (g.gtk_box_append)(header, s.title);
    (g.gtk_box_append)(header, button(s, "Открыть PNG", on_open as *const (), data));
    s.save_button = button(s, "Сохранить как PNG", on_save as *const (), data);
    (g.gtk_widget_set_sensitive)(s.save_button, 0);
    (g.gtk_box_append)(header, s.save_button);
    (g.gtk_box_append)(root, header);
    let pictures = (g.gtk_box_new)(0, 10);
    (g.gtk_widget_set_vexpand)(pictures, 1);
    for (name, before) in [("ДО · оригинал", true), ("ПОСЛЕ · предпросмотр", false)]
    {
        let panel = (g.gtk_box_new)(1, 6);
        (g.gtk_widget_set_hexpand)(panel, 1);
        (g.gtk_widget_set_vexpand)(panel, 1);
        (g.gtk_box_append)(panel, (g.gtk_label_new)(c(name).as_ptr()));
        let pic = (g.gtk_picture_new)();
        (g.gtk_picture_set_can_shrink)(pic, 1);
        (g.gtk_widget_set_hexpand)(pic, 1);
        (g.gtk_widget_set_vexpand)(pic, 1);
        (g.gtk_widget_set_size_request)(pic, 300, 160);
        (g.gtk_box_append)(panel, pic);
        (g.gtk_box_append)(pictures, panel);
        if before {
            s.before = pic
        } else {
            s.after = pic
        }
    }
    (g.gtk_box_append)(root, pictures);
    let library = (g.gtk_box_new)(0, 8);
    (g.gtk_box_append)(
        library,
        button(s, "Импорт LUT .cube", on_import as *const (), data),
    );
    s.search = (g.gtk_entry_new)();
    (g.gtk_entry_set_placeholder_text)(s.search, c"Поиск сохранённых LUT".as_ptr());
    (g.gtk_widget_set_hexpand)(s.search, 1);
    (g.gtk_box_append)(library, s.search);
    s.combo = (g.gtk_combo_box_text_new)();
    (g.gtk_widget_set_hexpand)(s.combo, 1);
    (g.gtk_box_append)(library, s.combo);
    s.favorite = button(s, "☆ В избранное", on_favorite as *const (), data);
    (g.gtk_box_append)(library, s.favorite);
    (g.gtk_box_append)(root, library);
    let controls = (g.gtk_box_new)(1, 3);
    s.brightness = labeled_scale(s, controls, "Яркость", -100., 100., 0.);
    s.contrast = labeled_scale(s, controls, "Контраст", -100., 100., 0.);
    s.saturation = labeled_scale(s, controls, "Насыщенность", -100., 100., 0.);
    s.intensity = labeled_scale(s, controls, "Сила LUT", 0., 100., 100.);
    for scale in [s.brightness, s.contrast, s.saturation, s.intensity] {
        s.g.connect(scale, "value-changed", on_adjust as *const (), data);
    }
    (g.gtk_box_append)(root, controls);
    s.status = (g.gtk_label_new)(c"PNG · .cube 1D/3D · источник не изменяется".as_ptr());
    (g.gtk_label_set_xalign)(s.status, 0.0);
    (g.gtk_label_set_ellipsize)(s.status, 3);
    (g.gtk_box_append)(root, s.status);
    s.combo_handler = s.g.connect(s.combo, "changed", on_combo as *const (), data);
    s.g.connect(s.search, "changed", on_search as *const (), data);
    s.timer = (g.g_timeout_add)(30, Some(on_timer), data);
    s.refresh_library();
}
unsafe extern "C" fn on_activate(app: Ptr, data: Ptr) {
    (*(data as *mut State)).app = app;
    create_window(data);
    let window = (*(data as *mut State)).window;
    let present = (*(data as *mut State)).g.gtk_window_present;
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
    if files.is_null() || count < 1 {
        return;
    }
    let s = &mut *(data as *mut State);
    let p = (s.g.g_file_get_path)(*files);
    if p.is_null() {
        s.status("Поддерживаются только локальные файлы.");
        return;
    }
    let path = PathBuf::from(OsString::from_vec(CStr::from_ptr(p).to_bytes().to_vec()));
    (s.g.g_free)(p.cast());
    s.open_image(path);
}
fn startup_error(text: &str) {
    eprintln!("NexoraColor: {text}");
    if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        let _ = std::process::Command::new("kdialog")
            .arg("--error")
            .arg(text)
            .status();
    }
}
fn main() {
    if std::env::args_os().any(|a| a == "--version") {
        println!("NexoraColor {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    unsafe {
        let g = match Gtk::load() {
            Ok(g) => g,
            Err(e) => {
                startup_error(&e);
                std::process::exit(1);
            }
        };
        let mut config = library::config_path().ok();
        let entries = match config.as_ref().map(|p| library::load(p)) {
            Some(Ok(e)) => e,
            Some(Err(e)) => {
                eprintln!(
                    "NexoraColor: {e}; запись списка отключена, чтобы не повредить настройки."
                );
                config = None;
                Vec::new()
            }
            None => Vec::new(),
        };
        let (tx, rx) = mpsc::channel();
        let mut s = Box::new(State {
            g,
            app: null_mut(),
            window: null_mut(),
            status: null_mut(),
            before: null_mut(),
            after: null_mut(),
            title: null_mut(),
            brightness: null_mut(),
            contrast: null_mut(),
            saturation: null_mut(),
            intensity: null_mut(),
            search: null_mut(),
            combo: null_mut(),
            combo_handler: 0,
            favorite: null_mut(),
            save_button: null_mut(),
            dialog: null_mut(),
            dialog_kind: None,
            timer: 0,
            closed: false,
            config,
            entries,
            visible: Vec::new(),
            selected: None,
            lut: None,
            source: None,
            preview: None,
            source_path: None,
            adjustments: Adjustments::default(),
            generation: 0,
            dirty: false,
            last_change: Instant::now(),
            working: false,
            loading: false,
            saving: false,
            tx,
            rx,
        });
        let app = (s.g.gtk_application_new)(c(APP_ID).as_ptr(), 1 << 2);
        if app.is_null() {
            startup_error("Не удалось создать приложение GTK4.");
            std::process::exit(1);
        }
        s.app = app;
        let data = (&mut *s as *mut State).cast();
        s.g.connect(app, "activate", on_activate as *const (), data);
        s.g.connect(app, "open", on_application_open as *const (), data);
        let args: Vec<CString> = std::env::args_os()
            .map(|v| CString::new(v.as_os_str().as_bytes()).expect("аргумент без NUL"))
            .collect();
        let mut argv: Vec<*mut c_char> = args.iter().map(|a| a.as_ptr() as *mut c_char).collect();
        argv.push(ptr::null_mut());
        let result = (s.g.g_application_run)(app, args.len() as c_int, argv.as_mut_ptr());
        if s.timer != 0 {
            (s.g.g_source_remove)(s.timer);
        }
        (s.g.g_object_unref)(app);
        std::process::exit(result);
    }
}
