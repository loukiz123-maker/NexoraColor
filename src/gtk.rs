//! Runtime-loaded subset of GTK4. The library remains loaded until exit.
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::{mem, ptr};
pub type Ptr = *mut c_void;
type Callback = unsafe extern "C" fn();
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Ptr;
    fn dlsym(handle: Ptr, name: *const c_char) -> Ptr;
}
unsafe fn sym<T: Copy>(handle: Ptr, name: &str) -> Result<T, String> {
    let c = CString::new(name).unwrap();
    let p = dlsym(handle, c.as_ptr());
    if p.is_null() {
        Err(format!("В GTK4 не найдена функция {name}. Обновите GTK4."))
    } else {
        Ok(mem::transmute_copy(&p))
    }
}
macro_rules! api {($($field:ident:$ty:ty),+ $(,)?)=>{
    pub struct Gtk{$(pub $field:$ty),+}
    impl Gtk {pub unsafe fn load()->Result<Self,String>{let h=dlopen(c"libgtk-4.so.1".as_ptr(),2|0x100);if h.is_null(){return Err("Не найдена GTK4. Установите пакет gtk4.".into());}Ok(Self{$($field:sym(h,stringify!($field))?),+})}}
}}
api!(
 gtk_application_new:unsafe extern "C" fn(*const c_char,c_uint)->Ptr,
 g_application_run:unsafe extern "C" fn(Ptr,c_int,*mut *mut c_char)->c_int,
 g_signal_connect_data:unsafe extern "C" fn(Ptr,*const c_char,Option<Callback>,Ptr,Ptr,c_uint)->usize,
 g_signal_handler_block:unsafe extern "C" fn(Ptr,usize),
 g_signal_handler_unblock:unsafe extern "C" fn(Ptr,usize),
 g_object_unref:unsafe extern "C" fn(Ptr),
 g_bytes_new:unsafe extern "C" fn(*const c_void,usize)->Ptr,
 g_bytes_unref:unsafe extern "C" fn(Ptr),
 g_timeout_add:unsafe extern "C" fn(c_uint,Option<unsafe extern "C" fn(Ptr)->c_int>,Ptr)->c_uint,
 g_source_remove:unsafe extern "C" fn(c_uint)->c_int,
 g_file_get_path:unsafe extern "C" fn(Ptr)->*mut c_char,
 g_free:unsafe extern "C" fn(Ptr),
 gtk_application_window_new:unsafe extern "C" fn(Ptr)->Ptr,
 gtk_window_set_title:unsafe extern "C" fn(Ptr,*const c_char),
 gtk_window_set_icon_name:unsafe extern "C" fn(Ptr,*const c_char),
 gtk_window_set_default_size:unsafe extern "C" fn(Ptr,c_int,c_int),
 gtk_window_set_child:unsafe extern "C" fn(Ptr,Ptr),
 gtk_window_present:unsafe extern "C" fn(Ptr),
 gtk_box_new:unsafe extern "C" fn(c_int,c_int)->Ptr,
 gtk_box_append:unsafe extern "C" fn(Ptr,Ptr),
 gtk_widget_set_hexpand:unsafe extern "C" fn(Ptr,c_int),
 gtk_widget_set_vexpand:unsafe extern "C" fn(Ptr,c_int),
 gtk_widget_set_size_request:unsafe extern "C" fn(Ptr,c_int,c_int),
 gtk_widget_set_sensitive:unsafe extern "C" fn(Ptr,c_int),
 gtk_widget_set_margin_top:unsafe extern "C" fn(Ptr,c_int),
 gtk_widget_set_margin_bottom:unsafe extern "C" fn(Ptr,c_int),
 gtk_widget_set_margin_start:unsafe extern "C" fn(Ptr,c_int),
 gtk_widget_set_margin_end:unsafe extern "C" fn(Ptr,c_int),
 gtk_label_new:unsafe extern "C" fn(*const c_char)->Ptr,
 gtk_label_set_text:unsafe extern "C" fn(Ptr,*const c_char),
 gtk_label_set_xalign:unsafe extern "C" fn(Ptr,f32),
 gtk_label_set_ellipsize:unsafe extern "C" fn(Ptr,c_int),
 gtk_button_new_with_label:unsafe extern "C" fn(*const c_char)->Ptr,
 gtk_button_set_label:unsafe extern "C" fn(Ptr,*const c_char),
 gtk_picture_new:unsafe extern "C" fn()->Ptr,
 gtk_picture_set_can_shrink:unsafe extern "C" fn(Ptr,c_int),
 gtk_picture_set_paintable:unsafe extern "C" fn(Ptr,Ptr),
 gdk_memory_texture_new:unsafe extern "C" fn(c_int,c_int,c_int,Ptr,usize)->Ptr,
 gtk_scale_new_with_range:unsafe extern "C" fn(c_int,f64,f64,f64)->Ptr,
 gtk_scale_set_draw_value:unsafe extern "C" fn(Ptr,c_int),
 gtk_range_set_value:unsafe extern "C" fn(Ptr,f64),
 gtk_range_get_value:unsafe extern "C" fn(Ptr)->f64,
 gtk_combo_box_text_new:unsafe extern "C" fn()->Ptr,
 gtk_combo_box_text_append_text:unsafe extern "C" fn(Ptr,*const c_char),
 gtk_combo_box_text_remove_all:unsafe extern "C" fn(Ptr),
 gtk_combo_box_set_active:unsafe extern "C" fn(Ptr,c_int),
 gtk_combo_box_get_active:unsafe extern "C" fn(Ptr)->c_int,
 gtk_entry_new:unsafe extern "C" fn()->Ptr,
 gtk_entry_set_placeholder_text:unsafe extern "C" fn(Ptr,*const c_char),
 gtk_editable_get_text:unsafe extern "C" fn(Ptr)->*const c_char,
 gtk_editable_set_text:unsafe extern "C" fn(Ptr,*const c_char),
 gtk_editable_set_width_chars:unsafe extern "C" fn(Ptr,c_int),
 gtk_scale_set_digits:unsafe extern "C" fn(Ptr,c_int),
 gtk_file_chooser_native_new:unsafe extern "C" fn(*const c_char,Ptr,c_int,*const c_char,*const c_char)->Ptr,
 gtk_file_chooser_get_file:unsafe extern "C" fn(Ptr)->Ptr,
 gtk_file_chooser_set_current_name:unsafe extern "C" fn(Ptr,*const c_char),
 gtk_native_dialog_show:unsafe extern "C" fn(Ptr),
 gtk_native_dialog_destroy:unsafe extern "C" fn(Ptr)
);
impl Gtk {
    pub unsafe fn connect(&self, obj: Ptr, signal: &str, callback: *const (), data: Ptr) -> usize {
        let s = CString::new(signal).unwrap();
        let cb: Callback = mem::transmute(callback);
        (self.g_signal_connect_data)(obj, s.as_ptr(), Some(cb), data, ptr::null_mut(), 0)
    }
}
