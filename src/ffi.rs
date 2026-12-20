//! Minimal runtime-loaded GTK4 and libmpv C APIs. Libraries stay loaded for
//! the process lifetime, including while GTK may still dispatch callbacks.
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::mem;
use std::ptr;

pub type Ptr = *mut c_void;
pub type Callback = unsafe extern "C" fn();
pub type Source = Option<unsafe extern "C" fn(Ptr) -> c_int>;

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Ptr;
    fn dlsym(handle: Ptr, name: *const c_char) -> Ptr;
}

unsafe fn open(names: &[&str]) -> Result<Ptr, String> {
    for name in names {
        let name = CString::new(*name).unwrap();
        let handle = dlopen(name.as_ptr(), 2 | 0x100); // RTLD_NOW | RTLD_GLOBAL
        if !handle.is_null() {
            return Ok(handle);
        }
    }
    Err(format!(
        "Не найдена системная библиотека {}",
        names.join(" или ")
    ))
}
unsafe fn sym<T: Copy>(handle: Ptr, name: &str) -> Result<T, String> {
    let name_c = CString::new(name).unwrap();
    let symbol = dlsym(handle, name_c.as_ptr());
    if symbol.is_null() {
        return Err(format!(
            "Не найдена функция {name}. Обновите системные библиотеки."
        ));
    }
    debug_assert_eq!(mem::size_of::<T>(), mem::size_of::<Ptr>());
    Ok(mem::transmute_copy(&symbol))
}

macro_rules! api {
    ($name:ident, $handle:ident, $( $field:ident : $t:ty ),+ $(,)?) => {
        pub struct $name { $(pub $field: $t),+ }
        impl $name {
            unsafe fn load($handle: Ptr) -> Result<Self, String> {
                Ok(Self { $($field: sym::<$t>($handle, stringify!($field))?),+ })
            }
        }
    }
}
api!(Gtk, h,
    gtk_disable_setlocale: unsafe extern "C" fn(),
    gtk_application_new: unsafe extern "C" fn(*const c_char, c_uint) -> Ptr,
    g_application_run: unsafe extern "C" fn(Ptr, c_int, *mut *mut c_char) -> c_int,
    g_signal_connect_data: unsafe extern "C" fn(Ptr, *const c_char, Option<Callback>, Ptr, Ptr, c_uint) -> usize,
    g_object_unref: unsafe extern "C" fn(Ptr),
    g_signal_handler_block: unsafe extern "C" fn(Ptr, usize),
    g_signal_handler_unblock: unsafe extern "C" fn(Ptr, usize),
    g_timeout_add: unsafe extern "C" fn(c_uint, Source, Ptr) -> c_uint,
    g_source_remove: unsafe extern "C" fn(c_uint) -> c_int,
    g_file_get_path: unsafe extern "C" fn(Ptr) -> *mut c_char,
    g_value_get_boxed: unsafe extern "C" fn(Ptr) -> Ptr,
    gdk_file_list_get_type: unsafe extern "C" fn() -> usize,
    gdk_file_list_get_files: unsafe extern "C" fn(Ptr) -> Ptr,
    gtk_drop_target_new: unsafe extern "C" fn(usize, c_uint) -> Ptr,
    g_free: unsafe extern "C" fn(Ptr),
    gtk_application_window_new: unsafe extern "C" fn(Ptr) -> Ptr,
    gtk_window_set_icon_name: unsafe extern "C" fn(Ptr, *const c_char),
    gtk_window_set_title: unsafe extern "C" fn(Ptr, *const c_char),
    gtk_window_set_default_size: unsafe extern "C" fn(Ptr, c_int, c_int),
    gtk_window_set_child: unsafe extern "C" fn(Ptr, Ptr),
    gtk_window_present: unsafe extern "C" fn(Ptr),
    gtk_window_fullscreen: unsafe extern "C" fn(Ptr),
    gtk_window_unfullscreen: unsafe extern "C" fn(Ptr),
    gtk_widget_set_hexpand: unsafe extern "C" fn(Ptr, c_int),
    gtk_widget_set_vexpand: unsafe extern "C" fn(Ptr, c_int),
    gtk_widget_set_size_request: unsafe extern "C" fn(Ptr, c_int, c_int),
    gtk_widget_set_tooltip_text: unsafe extern "C" fn(Ptr, *const c_char),
    gtk_widget_set_margin_top: unsafe extern "C" fn(Ptr, c_int),
    gtk_widget_set_margin_bottom: unsafe extern "C" fn(Ptr, c_int),
    gtk_widget_set_margin_start: unsafe extern "C" fn(Ptr, c_int),
    gtk_widget_set_margin_end: unsafe extern "C" fn(Ptr, c_int),
    gtk_widget_get_width: unsafe extern "C" fn(Ptr) -> c_int,
    gtk_widget_get_height: unsafe extern "C" fn(Ptr) -> c_int,
    gtk_widget_get_scale_factor: unsafe extern "C" fn(Ptr) -> c_int,
    gtk_widget_add_controller: unsafe extern "C" fn(Ptr, Ptr),
    gtk_box_new: unsafe extern "C" fn(c_int, c_int) -> Ptr,
    gtk_box_append: unsafe extern "C" fn(Ptr, Ptr),
    gtk_button_new_with_label: unsafe extern "C" fn(*const c_char) -> Ptr,
    gtk_button_set_label: unsafe extern "C" fn(Ptr, *const c_char),
    gtk_label_new: unsafe extern "C" fn(*const c_char) -> Ptr,
    gtk_label_set_text: unsafe extern "C" fn(Ptr, *const c_char),
    gtk_label_set_xalign: unsafe extern "C" fn(Ptr, f32),
    gtk_label_set_ellipsize: unsafe extern "C" fn(Ptr, c_int),
    gtk_label_set_max_width_chars: unsafe extern "C" fn(Ptr, c_int),
    gtk_combo_box_text_new: unsafe extern "C" fn() -> Ptr,
    gtk_combo_box_text_append_text: unsafe extern "C" fn(Ptr, *const c_char),
    gtk_combo_box_text_remove_all: unsafe extern "C" fn(Ptr),
    gtk_combo_box_set_active: unsafe extern "C" fn(Ptr, c_int),
    gtk_combo_box_get_active: unsafe extern "C" fn(Ptr) -> c_int,
    gtk_scale_new_with_range: unsafe extern "C" fn(c_int, f64, f64, f64) -> Ptr,
    gtk_scale_set_draw_value: unsafe extern "C" fn(Ptr, c_int),
    gtk_range_get_value: unsafe extern "C" fn(Ptr) -> f64,
    gtk_range_set_value: unsafe extern "C" fn(Ptr, f64),
    gtk_widget_set_sensitive: unsafe extern "C" fn(Ptr, c_int),
    gtk_gl_area_new: unsafe extern "C" fn() -> Ptr,
    gtk_gl_area_make_current: unsafe extern "C" fn(Ptr),
    gtk_gl_area_get_error: unsafe extern "C" fn(Ptr) -> Ptr,
    gtk_gl_area_set_auto_render: unsafe extern "C" fn(Ptr, c_int),
    gtk_gl_area_queue_render: unsafe extern "C" fn(Ptr),
    gtk_file_chooser_native_new: unsafe extern "C" fn(*const c_char, Ptr, c_int, *const c_char, *const c_char) -> Ptr,
    gtk_file_chooser_get_file: unsafe extern "C" fn(Ptr) -> Ptr,
    gtk_native_dialog_show: unsafe extern "C" fn(Ptr),
    gtk_native_dialog_destroy: unsafe extern "C" fn(Ptr),
    gtk_event_controller_key_new: unsafe extern "C" fn() -> Ptr,
    gtk_settings_get_default: unsafe extern "C" fn() -> Ptr,
    g_object_set: unsafe extern "C" fn(Ptr, *const c_char, ...),
);
api!(Mpv, h,
    mpv_create: unsafe extern "C" fn() -> Ptr,
    mpv_set_option_string: unsafe extern "C" fn(Ptr, *const c_char, *const c_char) -> c_int,
    mpv_initialize: unsafe extern "C" fn(Ptr) -> c_int,
    mpv_terminate_destroy: unsafe extern "C" fn(Ptr),
    mpv_error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    mpv_command_async: unsafe extern "C" fn(Ptr, u64, *const *const c_char) -> c_int,
    mpv_observe_property: unsafe extern "C" fn(Ptr, u64, *const c_char, c_int) -> c_int,
    mpv_wait_event: unsafe extern "C" fn(Ptr, f64) -> *const MpvEvent,
    mpv_render_context_create: unsafe extern "C" fn(*mut Ptr, Ptr, *mut RenderParam) -> c_int,
    mpv_render_context_set_update_callback: unsafe extern "C" fn(Ptr, Option<unsafe extern "C" fn(Ptr)>, Ptr),
    mpv_render_context_render: unsafe extern "C" fn(Ptr, *mut RenderParam) -> c_int,
    mpv_render_context_free: unsafe extern "C" fn(Ptr),
);

#[repr(C)]
pub struct RenderParam {
    pub kind: c_int,
    pub data: Ptr,
}
#[repr(C)]
pub struct GlInit {
    pub get_proc_address: Option<unsafe extern "C" fn(Ptr, *const c_char) -> Ptr>,
    pub ctx: Ptr,
    pub extra_exts: Ptr,
}
#[repr(C)]
pub struct GlFbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}
#[repr(C)]
pub struct MpvEvent {
    pub id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: Ptr,
}
#[repr(C)]
pub struct MpvProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: Ptr,
}
// ABI layout from mpv/client.h. Nodes and their pointees are owned by mpv
// and only valid until the next mpv_wait_event call.
#[repr(C)]
#[derive(Clone, Copy)]
pub union MpvNodeValue {
    pub string: *mut c_char,
    pub flag: c_int,
    pub int64: i64,
    pub list: *mut MpvNodeList,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MpvNode {
    pub value: MpvNodeValue,
    pub format: c_int,
}
#[repr(C)]
pub struct MpvNodeList {
    pub num: c_int,
    pub values: *mut MpvNode,
    pub keys: *mut *mut c_char,
}
#[repr(C)]
pub struct MpvEndFile {
    pub reason: c_int,
    pub error: c_int,
}

pub struct Api {
    pub gtk: Gtk,
    pub mpv: Mpv,
}
impl Api {
    pub unsafe fn load() -> Result<Self, String> {
        let gtk = open(&["libgtk-4.so.1"]).map_err(|e| format!("{e}. Установите пакет gtk4."))?;
        let _ = open(&["libEGL.so.1"]);
        let _ = open(&["libGL.so.1"]);
        let mpv = open(&["libmpv.so.2", "libmpv.so.1", "libmpv.so"])
            .map_err(|e| format!("{e}. Установите пакет mpv."))?;
        Ok(Self {
            gtk: Gtk::load(gtk)?,
            mpv: Mpv::load(mpv)?,
        })
    }
    pub unsafe fn connect(&self, obj: Ptr, signal: &str, callback: *const (), data: Ptr) -> usize {
        let signal = CString::new(signal).unwrap();
        let callback: Callback = mem::transmute(callback);
        (self.gtk.g_signal_connect_data)(
            obj,
            signal.as_ptr(),
            Some(callback),
            data,
            ptr::null_mut(),
            0,
        )
    }
    pub unsafe fn error(&self, code: c_int) -> String {
        let p = (self.mpv.mpv_error_string)(code);
        if p.is_null() {
            return format!("ошибка {code}");
        }
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

// GTK can use either GLX or EGL (Wayland). Try the process exports and both
// platform loaders; no window ID or X11-only embedding is used.
pub unsafe extern "C" fn gl_proc(_: Ptr, name: *const c_char) -> Ptr {
    let direct = dlsym(ptr::null_mut(), name);
    if !direct.is_null() {
        return direct;
    }
    for loader in [
        b"eglGetProcAddress\0".as_slice(),
        b"glXGetProcAddressARB\0".as_slice(),
    ] {
        let p = dlsym(ptr::null_mut(), loader.as_ptr().cast());
        if !p.is_null() {
            let get: unsafe extern "C" fn(*const c_char) -> Ptr = mem::transmute(p);
            let symbol = get(name);
            if !symbol.is_null() {
                return symbol;
            }
        }
    }
    ptr::null_mut()
}
