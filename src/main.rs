mod gtk;
use gtk::{Gtk, Ptr};
use nexoracolor::{
    autocolor::{self, AutoMode},
    grade::{self, Grade},
    history::{History, Snapshot},
    library::{self, Entry},
    lut::Lut,
    nexora::{self, Effect},
    png,
    preset::{LutRef, Preset},
    Image,
};
use std::ffi::{c_char, c_int, CStr, CString, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{self, null_mut};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const APP_ID: &str = "io.github.loukiz123_maker.NexoraColor";
const PREVIEW_LIMIT: u32 = 1100;
/// Debounce before the preview is recomputed (milliseconds).
const PREVIEW_IDLE_MS: u64 = 100;
/// Strength of every automatic suggestion; the mode already limits the result.
const AUTO_STRENGTH: f32 = 1.0;
/// Slider index of the LUT mix; every other slider maps onto a [`Grade`] field.
const LUT_MIX_FIELD: usize = 13;

fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}

/// One manual control: a slider plus a numeric field, both in the same units.
struct FieldSpec {
    label: &'static str,
    min: f64,
    max: f64,
    neutral: f64,
    step: f64,
    /// Slider units per grade unit (`100` shows hundredths).
    scale: f64,
    digits: u32,
}

const FIELDS: [FieldSpec; 14] = [
    FieldSpec {
        label: "Яркость",
        min: -1.0,
        max: 1.0,
        neutral: 0.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Экспозиция",
        min: -3.0,
        max: 3.0,
        neutral: 0.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Контраст",
        min: 0.0,
        max: 3.0,
        neutral: 1.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Насыщенность",
        min: 0.0,
        max: 3.0,
        neutral: 1.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Вибрация",
        min: -1.0,
        max: 1.0,
        neutral: 0.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Температура",
        min: -1.0,
        max: 1.0,
        neutral: 0.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Тинт",
        min: -1.0,
        max: 1.0,
        neutral: 0.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Тени",
        min: -1.0,
        max: 1.0,
        neutral: 0.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Средние тона",
        min: -1.0,
        max: 1.0,
        neutral: 0.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Света",
        min: -1.0,
        max: 1.0,
        neutral: 0.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Уровни: чёрное",
        min: 0.0,
        max: 1.0,
        neutral: 0.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Уровни: белое",
        min: 0.0,
        max: 1.0,
        neutral: 1.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Уровни: гамма",
        min: 0.1,
        max: 4.0,
        neutral: 1.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
    FieldSpec {
        label: "Сила LUT",
        min: 0.0,
        max: 1.0,
        neutral: 1.0,
        step: 0.01,
        scale: 100.0,
        digits: 0,
    },
];

fn field_value(source: &Grade, index: usize) -> f32 {
    match index {
        0 => source.brightness,
        1 => source.exposure,
        2 => source.contrast,
        3 => source.saturation,
        4 => source.vibrance,
        5 => source.temperature,
        6 => source.tint,
        7 => source.shadows,
        8 => source.midtones,
        9 => source.highlights,
        10 => source.levels.black_in,
        11 => source.levels.white_in,
        12 => source.levels.gamma,
        _ => 0.0,
    }
}

fn set_field(target: &mut Grade, index: usize, value: f32) {
    match index {
        0 => target.brightness = value,
        1 => target.exposure = value,
        2 => target.contrast = value,
        3 => target.saturation = value,
        4 => target.vibrance = value,
        5 => target.temperature = value,
        6 => target.tint = value,
        7 => target.shadows = value,
        8 => target.midtones = value,
        9 => target.highlights = value,
        10 => target.levels.black_in = value,
        11 => target.levels.white_in = value,
        12 => target.levels.gamma = value,
        _ => {}
    }
}

fn format_ui_value(spec: &FieldSpec, value: f64) -> String {
    format!("{:.*}", spec.digits as usize, value)
}

fn describe_grade(source: &Grade) -> String {
    format!(
        "контраст {:.2}, насыщенность {:.2}, экспозиция {:.2}, темп. {:.2}, тинт {:.2}",
        source.contrast, source.saturation, source.exposure, source.temperature, source.tint
    )
}

#[derive(Clone, Copy)]
enum Dialog {
    Image,
    Lut,
    Save,
    PresetSave,
    PresetLoad,
    Studio,
}

struct LoadedPreset {
    preset: Preset,
    warnings: Vec<String>,
    migrated_from: Option<u32>,
    lut: Option<Arc<Lut>>,
    lut_error: Option<String>,
}

enum Work {
    Loaded(Result<(PathBuf, Image), String>),
    Preview(u64, Result<Image, String>),
    Saved(Result<PathBuf, String>),
    Auto(AutoMode, Result<autocolor::Suggestion, String>),
    PresetSaved(Result<PathBuf, String>),
    PresetLoaded(Box<Result<LoadedPreset, String>>),
    StudioSaved(Result<(PathBuf, String), String>),
}

struct State {
    g: Gtk,
    app: Ptr,
    window: Ptr,
    status: Ptr,
    before: Ptr,
    after: Ptr,
    title: Ptr,
    scales: [Ptr; 14],
    fields: [Ptr; 14],
    search: Ptr,
    combo: Ptr,
    combo_handler: usize,
    favorite: Ptr,
    save_button: Ptr,
    undo_button: Ptr,
    redo_button: Ptr,
    compare_button: Ptr,
    reset_button: Ptr,
    studio_button: Ptr,
    preset_save_button: Ptr,
    preset_load_button: Ptr,
    auto_buttons: [Ptr; 3],
    dialog: Ptr,
    dialog_kind: Option<Dialog>,
    timer: u32,
    closed: bool,
    config: Option<PathBuf>,
    entries: Vec<Entry>,
    visible: Vec<usize>,
    selected: Option<usize>,
    lut: Option<Arc<Lut>>,
    lut_path: Option<PathBuf>,
    lut_mix: f32,
    source: Option<Arc<Image>>,
    preview: Option<Arc<Image>>,
    source_path: Option<PathBuf>,
    grade: Grade,
    history: History,
    effect: Effect,
    effect_intensity: f32,
    compare_original: bool,
    generation: u64,
    dirty: bool,
    pending_history: Option<String>,
    last_change: Instant,
    working: bool,
    loading: bool,
    saving: bool,
    auto_working: bool,
    writing: bool,
    syncing: bool,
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

    fn snapshot(&self, label: &str) -> Snapshot {
        Snapshot {
            label: label.to_owned(),
            grade: self.grade,
            lut: self.lut.clone(),
            lut_path: self.lut_path.clone(),
            lut_mix: self.lut_mix,
        }
    }

    /// Marks the preview as outdated without creating an undo step.
    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.dirty = true;
        self.last_change = Instant::now();
    }

    /// Marks the preview as outdated and schedules one undo step with `label`.
    fn mark_dirty(&mut self, label: &str) {
        self.invalidate();
        self.pending_history = Some(label.to_owned());
    }

    unsafe fn flush_history(&mut self) {
        if let Some(label) = self.pending_history.take() {
            let snapshot = self.snapshot(&label);
            self.history.push(snapshot);
            self.update_history_buttons();
        }
    }

    unsafe fn update_history_buttons(&self) {
        if self.undo_button.is_null() || self.redo_button.is_null() {
            return;
        }
        (self.g.gtk_widget_set_sensitive)(
            self.undo_button,
            self.history.can_undo() as c_int,
        );
        (self.g.gtk_widget_set_sensitive)(
            self.redo_button,
            self.history.can_redo() as c_int,
        );
        (self.g.gtk_widget_set_sensitive)(
            self.compare_button,
            self.source.is_some() as c_int,
        );
        (self.g.gtk_widget_set_sensitive)(
            self.studio_button,
            self.source.is_some() as c_int,
        );
        (self.g.gtk_widget_set_sensitive)(
            self.preset_save_button,
            self.source.is_some() as c_int,
        );
    }

    fn ui_value(&self, index: usize) -> f64 {
        let raw = if index == LUT_MIX_FIELD {
            self.lut_mix
        } else {
            field_value(&self.grade, index)
        };
        f64::from(raw) * FIELDS[index].scale
    }

    unsafe fn set_field_text(&self, index: usize, value: f64) {
        let entry = self.fields[index];
        if entry.is_null() {
            return;
        }
        let text = format_ui_value(&FIELDS[index], value);
        (self.g.gtk_editable_set_text)(entry, c(&text).as_ptr());
    }

    /// Pushes the model into every slider and numeric field (guarded against feedback).
    unsafe fn sync_controls(&mut self) {
        self.syncing = true;
        for index in 0..FIELDS.len() {
            let value = self.ui_value(index);
            let scale = self.scales[index];
            if !scale.is_null() {
                (self.g.gtk_range_set_value)(scale, value);
            }
            self.set_field_text(index, value);
        }
        self.syncing = false;
    }

    /// Reads every slider back into the model.
    unsafe fn read_controls(&mut self) {
        let mut grade = self.grade;
        for index in 0..FIELDS.len() {
            let scale = self.scales[index];
            if scale.is_null() {
                continue;
            }
            let raw = (self.g.gtk_range_get_value)(scale) / FIELDS[index].scale;
            let value = raw as f32;
            if index == LUT_MIX_FIELD {
                self.lut_mix = grade::clamp_finite(value, 0.0, 1.0, 1.0);
            } else {
                set_field(&mut grade, index, value);
            }
        }
        self.grade = grade.sanitized();
        self.mark_dirty("Ручная настройка");
        self.syncing = true;
        for index in 0..FIELDS.len() {
            self.set_field_text(index, self.ui_value(index));
        }
        self.syncing = false;
    }

    unsafe fn apply_snapshot(&mut self, snapshot: Snapshot) {
        self.grade = snapshot.grade;
        self.lut = snapshot.lut;
        self.lut_path = snapshot.lut_path;
        self.lut_mix = snapshot.lut_mix;
        self.selected = self
            .lut_path
            .as_ref()
            .and_then(|path| self.entries.iter().position(|entry| &entry.path == path));
        self.sync_controls();
        self.refresh_library();
        self.invalidate();
        self.update_history_buttons();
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
        let grade = self.grade;
        let lut = self.lut.clone();
        let mix = self.lut_mix;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = match image.graded(&grade, lut.as_deref(), mix) {
                Ok(rendered) => png::save_new(&path, &rendered).map(|()| path),
                Err(error) => Err(error),
            };
            let _ = tx.send(Work::Saved(result));
        });
    }

    unsafe fn start_auto(&mut self, mode: AutoMode) {
        if self.auto_working {
            self.status("Автоцвет уже считается.");
            return;
        }
        let sample = self.preview.clone().or_else(|| self.source.clone());
        let Some(image) = sample else {
            self.status("Сначала откройте PNG.");
            return;
        };
        self.auto_working = true;
        for button in self.auto_buttons {
            if !button.is_null() {
                (self.g.gtk_widget_set_sensitive)(button, 0);
            }
        }
        self.status(&format!("{}…", mode.label()));
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = autocolor::auto_grade(&image, mode, AUTO_STRENGTH);
            let _ = tx.send(Work::Auto(mode, result));
        });
    }

    fn current_preset(&self, path: &Path) -> Preset {
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "preset".to_owned());
        let mut preset = Preset::new(&name, &self.grade);
        preset.lut = self.lut_path.as_ref().and_then(|lut_path| {
            self.lut
                .as_ref()
                .map(|lut| LutRef::from_lut(lut_path, lut))
        });
        preset.lut_mix = self.lut_mix;
        preset.effect = self.effect;
        preset.effect_intensity = self.effect_intensity;
        preset
    }

    unsafe fn start_preset_save(&mut self, path: PathBuf) {
        if self.writing {
            self.status("Запись файла уже выполняется.");
            return;
        }
        let preset = self.current_preset(&path);
        self.writing = true;
        (self.g.gtk_widget_set_sensitive)(self.preset_save_button, 0);
        self.status("Сохранение пресета…");
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = Preset::save_new(&path, &preset).map(|()| path);
            let _ = tx.send(Work::PresetSaved(result));
        });
    }

    unsafe fn start_preset_load(&mut self, path: PathBuf) {
        if self.writing {
            self.status("Запись файла уже выполняется.");
            return;
        }
        self.writing = true;
        (self.g.gtk_widget_set_sensitive)(self.preset_load_button, 0);
        self.status("Загрузка пресета…");
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<LoadedPreset, String> {
                let loaded = Preset::load(&path)?;
                let (lut, lut_error) = match &loaded.preset.lut {
                    Some(reference) => match Lut::from_file(&reference.path) {
                        Ok(lut) => (Some(Arc::new(lut)), None),
                        Err(error) => (
                            None,
                            Some(format!(
                                "LUT из пресета не загружен ({}): {error}",
                                reference.path.display()
                            )),
                        ),
                    },
                    None => (None, None),
                };
                Ok(LoadedPreset {
                    preset: loaded.preset,
                    warnings: loaded.warnings,
                    migrated_from: loaded.migrated_from,
                    lut,
                    lut_error,
                })
            })();
            let _ = tx.send(Work::PresetLoaded(Box::new(result)));
        });
    }

    unsafe fn start_studio_export(&mut self, path: PathBuf) {
        if self.writing {
            self.status("Запись файла уже выполняется.");
            return;
        }
        let grade = self.grade;
        let effect = self.effect;
        let intensity = self.effect_intensity;
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "NexoraStudio".to_owned());
        self.writing = true;
        (self.g.gtk_widget_set_sensitive)(self.studio_button, 0);
        self.status("Подготовка файла для NexoraStudio…");
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = nexora::save_new(&path, &grade, effect, intensity, &name);
            let _ = tx.send(Work::StudioSaved(result));
        });
    }

    unsafe fn apply_auto(&mut self, mode: AutoMode, suggestion: &autocolor::Suggestion) {
        self.grade = suggestion.grade;
        self.mark_dirty(mode.label());
        self.sync_controls();
        let mut text = format!("{}: {}.", mode.label(), describe_grade(&self.grade));
        if let Some(note) = suggestion.notes.first() {
            text.push(' ');
            text.push_str(note);
        }
        if suggestion.notes.len() > 1 {
            text.push_str(&format!(" (ещё замечаний: {})", suggestion.notes.len() - 1));
        }
        self.status(&text);
    }

    unsafe fn apply_loaded_preset(&mut self, loaded: &LoadedPreset) {
        self.grade = loaded.preset.grade;
        self.lut = loaded.lut.clone();
        self.lut_path = if loaded.lut.is_some() {
            loaded
                .preset
                .lut
                .as_ref()
                .map(|reference| reference.path.clone())
        } else {
            None
        };
        self.lut_mix = loaded.preset.lut_mix;
        self.effect = loaded.preset.effect;
        self.effect_intensity = loaded.preset.effect_intensity;
        self.selected = self
            .lut_path
            .as_ref()
            .and_then(|path| self.entries.iter().position(|entry| &entry.path == path));
        self.sync_controls();
        self.refresh_library();
        self.mark_dirty("Загрузка пресета");
        let mut text = format!("Пресет «{}» загружен.", loaded.preset.name);
        if let Some(version) = loaded.migrated_from {
            text.push_str(&format!(
                " Файл старого формата мигрирован (исходная версия {version})."
            ));
        }
        if let Some(error) = &loaded.lut_error {
            text.push(' ');
            text.push_str(error);
        }
        if !loaded.warnings.is_empty() {
            text.push_str(&format!(
                " Замечаний: {} (первое: {}).",
                loaded.warnings.len(),
                loaded.warnings[0]
            ));
        }
        self.status(&text);
    }

    unsafe fn poll(&mut self) {
        for _ in 0..16 {
            let Ok(work) = self.rx.try_recv() else { break };
            match work {
                Work::Loaded(result) => {
                    self.loading = false;
                    match result {
                        Ok((path, image)) => {
                            let preview = Arc::new(image.preview(PREVIEW_LIMIT));
                            self.source = Some(Arc::new(image));
                            self.preview = Some(preview.clone());
                            self.source_path = Some(path.clone());
                            self.picture(self.before, &preview);
                            self.picture(self.after, &preview);
                            self.compare_original = false;
                            if !self.compare_button.is_null() {
                                (self.g.gtk_button_set_label)(
                                    self.compare_button,
                                    c("До/После").as_ptr(),
                                );
                            }
                            (self.g.gtk_widget_set_sensitive)(self.save_button, 1);
                            let name = path
                                .file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy();
                            (self.g.gtk_label_set_text)(self.title, c(&name).as_ptr());
                            let opened = self.snapshot("открытие");
                            self.history.reset(opened);
                            self.pending_history = None;
                            self.invalidate();
                            self.update_history_buttons();
                            self.status(
                                "PNG открыт. Слева — оригинал; справа — обработка. Автоцвет и пресеты доступны.",
                            );
                        }
                        Err(e) => self.status(&e),
                    }
                }
                Work::Preview(gen, result) => {
                    self.working = false;
                    if gen == self.generation {
                        self.dirty = false;
                        match result {
                            Ok(image) => {
                                self.picture(self.after, &image);
                                if self.compare_original {
                                    if let Some(original) = self.preview.clone() {
                                        self.picture(self.after, &original);
                                    }
                                }
                                self.flush_history();
                                self.status("Предпросмотр обновлён.");
                            }
                            Err(e) => {
                                self.status(&e);
                                self.flush_history();
                            }
                        }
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
                Work::Auto(mode, result) => {
                    self.auto_working = false;
                    for button in self.auto_buttons {
                        if !button.is_null() {
                            (self.g.gtk_widget_set_sensitive)(button, 1);
                        }
                    }
                    match result {
                        Ok(suggestion) => self.apply_auto(mode, &suggestion),
                        Err(e) => self.status(&format!("{}: {e}", mode.label())),
                    }
                }
                Work::PresetSaved(result) => {
                    self.writing = false;
                    (self.g.gtk_widget_set_sensitive)(
                        self.preset_save_button,
                        self.source.is_some() as c_int,
                    );
                    match result {
                        Ok(path) => self.status(&format!(
                            "Пресет сохранён: {}. Существующие файлы не перезаписываются.",
                            path.display()
                        )),
                        Err(e) => self.status(&e),
                    }
                }
                Work::PresetLoaded(result) => {
                    self.writing = false;
                    (self.g.gtk_widget_set_sensitive)(self.preset_load_button, 1);
                    match *result {
                        Ok(loaded) => self.apply_loaded_preset(&loaded),
                        Err(e) => self.status(&format!("Пресет не загружен: {e}")),
                    }
                }
                Work::StudioSaved(result) => {
                    self.writing = false;
                    (self.g.gtk_widget_set_sensitive)(
                        self.studio_button,
                        self.source.is_some() as c_int,
                    );
                    match result {
                        Ok((path, summary)) => {
                            eprintln!("NexoraColor: {summary}");
                            self.status(&format!(
                                "Передано в NexoraStudio: {}. Поля клипа и строка FFmpeg записаны в файл; полная копия грейда тоже.",
                                path.display()
                            ));
                        }
                        Err(e) => self.status(&e),
                    }
                }
            }
        }
        if self.dirty && !self.working && self.last_change.elapsed() >= Duration::from_millis(PREVIEW_IDLE_MS)
        {
            if let Some(image) = self.preview.clone() {
                let tx = self.tx.clone();
                let lut = self.lut.clone();
                let grade = self.grade;
                let mix = self.lut_mix;
                let generation = self.generation;
                self.working = true;
                std::thread::spawn(move || {
                    let result = image.graded(&grade, lut.as_deref(), mix);
                    let _ = tx.send(Work::Preview(generation, result));
                });
            } else {
                self.dirty = false;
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
                path: path.clone(),
                favorite: false,
            });
            self.entries.len() - 1
        };
        self.selected = Some(index);
        self.lut = Some(Arc::new(lut));
        self.lut_path = Some(path);
        self.refresh_library();
        self.mark_dirty("Импорт LUT");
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
    let s = &mut *(data as *mut State);
    if s.saving || s.writing {
        s.status("Дождитесь завершения записи файла.");
        return 1;
    }
    let (dialog, destroy, unref) = {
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
        if matches!(kind, Dialog::Save | Dialog::Studio) && s.source.is_none() {
            s.status("Сначала откройте PNG.");
            return;
        }
        let (title, action, accept, suggested) = match kind {
            Dialog::Image => ("Открыть изображение PNG", 0, "Открыть", ""),
            Dialog::Lut => ("Импортировать LUT .cube", 0, "Импортировать", ""),
            Dialog::Save => ("Сохранить новый PNG", 1, "Сохранить", "nexoracolor-result.png"),
            Dialog::PresetSave => (
                "Сохранить пресет цвета",
                1,
                "Сохранить",
                "nexoracolor-preset.json",
            ),
            Dialog::PresetLoad => ("Загрузить пресет цвета", 0, "Загрузить", ""),
            Dialog::Studio => (
                "Передать в NexoraStudio",
                1,
                "Записать",
                "nexoracolor-studio-grade.json",
            ),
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
        if !suggested.is_empty() {
            (s.g.gtk_file_chooser_set_current_name)(d, c(suggested).as_ptr());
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
                    Some(Dialog::PresetSave) => s.start_preset_save(p),
                    Some(Dialog::PresetLoad) => s.start_preset_load(p),
                    Some(Dialog::Studio) => s.start_studio_export(p),
                    None => s.status("Диалог закрыт без действия."),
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
unsafe extern "C" fn on_preset_save(_: Ptr, data: Ptr) {
    show_dialog(data, Dialog::PresetSave)
}
unsafe extern "C" fn on_preset_load(_: Ptr, data: Ptr) {
    show_dialog(data, Dialog::PresetLoad)
}
unsafe extern "C" fn on_studio(_: Ptr, data: Ptr) {
    show_dialog(data, Dialog::Studio)
}

unsafe extern "C" fn on_auto_neutral(_: Ptr, data: Ptr) {
    (*(data as *mut State)).start_auto(AutoMode::NeutralBalance)
}
unsafe extern "C" fn on_auto_cinema(_: Ptr, data: Ptr) {
    (*(data as *mut State)).start_auto(AutoMode::CinemaSoft)
}
unsafe extern "C" fn on_auto_high(_: Ptr, data: Ptr) {
    (*(data as *mut State)).start_auto(AutoMode::HighContrast)
}

unsafe extern "C" fn on_reset(_: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    s.grade = Grade::neutral();
    s.lut_mix = 1.0;
    s.effect = Effect::None;
    s.effect_intensity = 1.0;
    s.compare_original = false;
    if !s.compare_button.is_null() {
        (s.g.gtk_button_set_label)(s.compare_button, c("До/После").as_ptr());
    }
    s.sync_controls();
    s.mark_dirty("Сброс");
    s.status("Настройки цвета сброшены к нейтральным. Отменить можно кнопкой «Отменить».");
}

unsafe extern "C" fn on_undo(_: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    match s.history.undo() {
        Some(snapshot) => {
            let label = snapshot.label.clone();
            s.apply_snapshot(snapshot);
            s.status(&format!("Отменено: {label}."));
        }
        None => s.status("Отменять нечего."),
    }
}

unsafe extern "C" fn on_redo(_: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    match s.history.redo() {
        Some(snapshot) => {
            let label = snapshot.label.clone();
            s.apply_snapshot(snapshot);
            s.status(&format!("Повторено: {label}."));
        }
        None => s.status("Повторять нечего."),
    }
}

unsafe extern "C" fn on_compare(_: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    if s.preview.is_none() {
        s.status("Сначала откройте PNG.");
        return;
    }
    s.compare_original = !s.compare_original;
    if s.compare_original {
        if let Some(original) = s.preview.clone() {
            s.picture(s.after, &original);
        }
        (s.g.gtk_button_set_label)(s.compare_button, c("Показать обработку").as_ptr());
        s.status("Справа показан исходник. Нажмите ещё раз, чтобы вернуть обработку.");
    } else {
        (s.g.gtk_button_set_label)(s.compare_button, c("До/После").as_ptr());
        s.invalidate();
        s.status("Справа снова обработка.");
    }
}

unsafe extern "C" fn on_adjust(_: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    if s.syncing {
        return;
    }
    s.read_controls();
}

unsafe extern "C" fn on_field_activate(entry: Ptr, data: Ptr) {
    let s = &mut *(data as *mut State);
    let Some(index) = (0..FIELDS.len()).find(|index| s.fields[*index] == entry) else {
        s.status("Неизвестное поле ввода.");
        return;
    };
    let raw = (s.g.gtk_editable_get_text)(entry);
    let text = if raw.is_null() {
        String::new()
    } else {
        CStr::from_ptr(raw).to_string_lossy().into_owned()
    };
    let spec = &FIELDS[index];
    let parsed = text.trim().replace(',', ".").parse::<f64>();
    match parsed {
        Ok(value) if value.is_finite() => {
            let low = spec.min * spec.scale;
            let high = spec.max * spec.scale;
            let clamped = value.clamp(low, high);
            if (clamped - value).abs() > 1e-9 {
                s.status(&format!(
                    "«{}» ограничено диапазоном {low}…{high}.",
                    spec.label
                ));
            }
            s.syncing = true;
            (s.g.gtk_range_set_value)(s.scales[index], clamped);
            s.syncing = false;
            s.read_controls();
            s.set_field_text(index, clamped);
        }
        _ => {
            s.status("Введите число, например -35 или 1.25.");
            let current = s.ui_value(index);
            s.set_field_text(index, current);
        }
    }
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
        s.lut_path = None;
        s.update_favorite();
        s.mark_dirty("Без LUT");
        return;
    }
    if active < 1 {
        return;
    }
    let Some(i) = s.visible.get((active - 1) as usize).copied() else {
        return;
    };
    let path = s.entries[i].path.clone();
    match Lut::from_file(&path) {
        Ok(lut) => {
            s.selected = Some(i);
            s.lut = Some(Arc::new(lut));
            s.lut_path = Some(path);
            s.update_favorite();
            s.mark_dirty("Выбор LUT");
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

/// One row: a caption, a slider and an exact numeric field, all in the same units.
unsafe fn labeled_scale(
    g: &Gtk,
    parent: Ptr,
    name: &str,
    spec: &FieldSpec,
    data: Ptr,
) -> (Ptr, Ptr) {
    let row = (g.gtk_box_new)(0, 8);
    let label = (g.gtk_label_new)(c(name).as_ptr());
    (g.gtk_widget_set_size_request)(label, 120, -1);
    (g.gtk_label_set_xalign)(label, 0.0);
    (g.gtk_box_append)(row, label);
    let scale = (g.gtk_scale_new_with_range)(
        0,
        spec.min * spec.scale,
        spec.max * spec.scale,
        spec.step * spec.scale,
    );
    (g.gtk_scale_set_draw_value)(scale, 1);
    (g.gtk_scale_set_digits)(scale, spec.digits as c_int);
    (g.gtk_widget_set_hexpand)(scale, 1);
    (g.gtk_range_set_value)(scale, spec.neutral * spec.scale);
    (g.gtk_box_append)(row, scale);
    let entry = (g.gtk_entry_new)();
    (g.gtk_editable_set_width_chars)(entry, 7);
    (g.gtk_editable_set_text)(
        entry,
        c(&format_ui_value(spec, spec.neutral * spec.scale)).as_ptr(),
    );
    (g.gtk_box_append)(row, entry);
    g.connect(entry, "activate", on_field_activate as *const (), data);
    (g.gtk_box_append)(parent, row);
    (scale, entry)
}

/// Builds all manual rows. Takes the loaded GTK API and the two widget arrays so the
/// caller keeps a shared borrow of `State` while the new widgets are stored.
unsafe fn build_controls(
    g: &Gtk,
    root: Ptr,
    scales: &mut [Ptr; 14],
    fields: &mut [Ptr; 14],
    data: Ptr,
) {
    let manual = (g.gtk_box_new)(1, 3);
    for index in 0..FIELDS.len() {
        let spec = &FIELDS[index];
        let (scale, entry) = labeled_scale(g, manual, spec.label, spec, data);
        scales[index] = scale;
        fields[index] = entry;
        g.connect(scale, "value-changed", on_adjust as *const (), data);
    }
    (g.gtk_box_append)(root, manual);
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
    (g.gtk_window_set_default_size)(s.window, 1180, 860);
    (g.gtk_widget_set_size_request)(s.window, 900, 620);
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
    for (name, before) in [("ДО · оригинал", true), ("ПОСЛЕ · предпросмотр", false)] {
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
    let actions = (g.gtk_box_new)(0, 8);
    for mode in AutoMode::ALL {
        let callback = match mode {
            AutoMode::NeutralBalance => on_auto_neutral as *const (),
            AutoMode::CinemaSoft => on_auto_cinema as *const (),
            AutoMode::HighContrast => on_auto_high as *const (),
        };
        let b = button(s, mode.label(), callback, data);
        let slot = match mode {
            AutoMode::NeutralBalance => 0,
            AutoMode::CinemaSoft => 1,
            AutoMode::HighContrast => 2,
        };
        s.auto_buttons[slot] = b;
        (g.gtk_box_append)(actions, b);
    }
    s.reset_button = button(s, "Сброс", on_reset as *const (), data);
    (g.gtk_box_append)(actions, s.reset_button);
    s.undo_button = button(s, "↶ Отменить", on_undo as *const (), data);
    (g.gtk_box_append)(actions, s.undo_button);
    s.redo_button = button(s, "↷ Повторить", on_redo as *const (), data);
    (g.gtk_box_append)(actions, s.redo_button);
    s.compare_button = button(s, "До/После", on_compare as *const (), data);
    (g.gtk_box_append)(actions, s.compare_button);
    s.preset_save_button = button(s, "Сохранить пресет", on_preset_save as *const (), data);
    (g.gtk_box_append)(actions, s.preset_save_button);
    s.preset_load_button = button(s, "Загрузить пресет", on_preset_load as *const (), data);
    (g.gtk_box_append)(actions, s.preset_load_button);
    s.studio_button = button(
        s,
        "Передать в NexoraStudio",
        on_studio as *const (),
        data,
    );
    (g.gtk_box_append)(actions, s.studio_button);
    (g.gtk_box_append)(root, actions);
    let library_box = (g.gtk_box_new)(0, 8);
    (g.gtk_box_append)(
        library_box,
        button(s, "Импорт LUT .cube", on_import as *const (), data),
    );
    s.search = (g.gtk_entry_new)();
    (g.gtk_entry_set_placeholder_text)(s.search, c"Поиск сохранённых LUT".as_ptr());
    (g.gtk_widget_set_hexpand)(s.search, 1);
    (g.gtk_box_append)(library_box, s.search);
    s.combo = (g.gtk_combo_box_text_new)();
    (g.gtk_widget_set_hexpand)(s.combo, 1);
    (g.gtk_box_append)(library_box, s.combo);
    s.favorite = button(s, "☆ В избранное", on_favorite as *const (), data);
    (g.gtk_box_append)(library_box, s.favorite);
    (g.gtk_box_append)(root, library_box);
    build_controls(g, root, &mut s.scales, &mut s.fields, data);
    s.status = (g.gtk_label_new)(
        c"PNG · .cube 1D/3D · пресеты JSON · NexoraStudio: eq+colorbalance".as_ptr(),
    );
    (g.gtk_label_set_xalign)(s.status, 0.0);
    (g.gtk_label_set_ellipsize)(s.status, 3);
    (g.gtk_box_append)(root, s.status);
    s.combo_handler = s.g.connect(s.combo, "changed", on_combo as *const (), data);
    s.g.connect(s.search, "changed", on_search as *const (), data);
    s.timer = (g.g_timeout_add)(30, Some(on_timer), data);
    s.refresh_library();
    s.sync_controls();
    s.update_history_buttons();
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
    if std::env::args_os().any(|a| a == "--nexora-info") {
        print!("{}", nexora::contract_summary());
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
        let grade = Grade::neutral();
        let history = History::new(Snapshot::new("старт", &grade));
        let mut s = Box::new(State {
            g,
            app: null_mut(),
            window: null_mut(),
            status: null_mut(),
            before: null_mut(),
            after: null_mut(),
            title: null_mut(),
            scales: [null_mut(); 14],
            fields: [null_mut(); 14],
            search: null_mut(),
            combo: null_mut(),
            combo_handler: 0,
            favorite: null_mut(),
            save_button: null_mut(),
            undo_button: null_mut(),
            redo_button: null_mut(),
            compare_button: null_mut(),
            reset_button: null_mut(),
            studio_button: null_mut(),
            preset_save_button: null_mut(),
            preset_load_button: null_mut(),
            auto_buttons: [null_mut(); 3],
            dialog: null_mut(),
            dialog_kind: None,
            timer: 0,
            closed: false,
            config,
            entries,
            visible: Vec::new(),
            selected: None,
            lut: None,
            lut_path: None,
            lut_mix: 1.0,
            source: None,
            preview: None,
            source_path: None,
            grade,
            history,
            effect: Effect::None,
            effect_intensity: 1.0,
            compare_original: false,
            generation: 0,
            dirty: false,
            pending_history: None,
            last_change: Instant::now(),
            working: false,
            loading: false,
            saving: false,
            auto_working: false,
            writing: false,
            syncing: false,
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
