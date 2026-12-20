//! Runtime libpng simplified API. Uses memory APIs to avoid overwriting files.
use crate::Image;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;

type Ptr = *mut c_void;
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> Ptr;
    fn dlsym(handle: Ptr, name: *const c_char) -> Ptr;
}
#[repr(C)]
struct PngImage {
    opaque: Ptr,
    version: u32,
    width: u32,
    height: u32,
    format: u32,
    flags: u32,
    colormap_entries: u32,
    warning_or_error: u32,
    message: [c_char; 64],
}
impl PngImage {
    fn empty() -> Self {
        Self {
            opaque: ptr::null_mut(),
            version: 1,
            width: 0,
            height: 0,
            format: 3,
            flags: 0,
            colormap_entries: 0,
            warning_or_error: 0,
            message: [0; 64],
        }
    }
    fn error(&self) -> String {
        unsafe {
            CStr::from_ptr(self.message.as_ptr())
                .to_string_lossy()
                .into_owned()
        }
    }
}
struct PngApi {
    begin: unsafe extern "C" fn(*mut PngImage, *const c_void, usize) -> c_int,
    finish:
        unsafe extern "C" fn(*mut PngImage, *const c_void, *mut c_void, i32, *mut c_void) -> c_int,
    write: unsafe extern "C" fn(
        *mut PngImage,
        *mut c_void,
        *mut usize,
        c_int,
        *const c_void,
        i32,
        *const c_void,
    ) -> c_int,
    free: unsafe extern "C" fn(*mut PngImage),
}
impl PngApi {
    unsafe fn load() -> Result<Self, String> {
        let h = dlopen(c"libpng16.so.16".as_ptr(), 2);
        if h.is_null() {
            return Err("Не найдена libpng16. Установите пакет libpng.".into());
        }
        unsafe fn sym<T: Copy>(h: Ptr, n: &CStr) -> Result<T, String> {
            let p = dlsym(h, n.as_ptr());
            if p.is_null() {
                Err(format!("В libpng отсутствует {}", n.to_string_lossy()))
            } else {
                Ok(std::mem::transmute_copy(&p))
            }
        }
        Ok(Self {
            begin: sym(h, c"png_image_begin_read_from_memory")?,
            finish: sym(h, c"png_image_finish_read")?,
            write: sym(h, c"png_image_write_to_memory")?,
            free: sym(h, c"png_image_free")?,
        })
    }
}
fn api() -> Result<&'static PngApi, String> {
    static API: OnceLock<Result<PngApi, String>> = OnceLock::new();
    API.get_or_init(|| unsafe { PngApi::load() })
        .as_ref()
        .map_err(Clone::clone)
}
pub fn load(path: &Path) -> Result<Image, String> {
    let meta = fs::metadata(path).map_err(|e| format!("Не удалось открыть изображение: {e}"))?;
    if meta.len() > 200_000_000 {
        return Err("PNG больше 200 МБ".into());
    }
    let bytes = fs::read(path).map_err(|e| format!("Не удалось прочитать PNG: {e}"))?;
    unsafe {
        let api = api()?;
        let mut p = PngImage::empty();
        if (api.begin)(&mut p, bytes.as_ptr().cast(), bytes.len()) == 0 {
            let e = p.error();
            (api.free)(&mut p);
            return Err(format!("Не удалось открыть PNG: {e}"));
        }
        let Some(image_len) = (p.width as usize)
            .checked_mul(p.height as usize)
            .and_then(|x| x.checked_mul(4))
        else {
            (api.free)(&mut p);
            return Err("Неверный размер PNG".into());
        };
        if p.width == 0
            || p.height == 0
            || p.width > 16384
            || p.height > 16384
            || image_len > 160_000_000
        {
            (api.free)(&mut p);
            return Err("Превышен предел изображения 40 Мп".into());
        }
        p.format = 3;
        let mut rgba = vec![0; image_len];
        if (api.finish)(
            &mut p,
            ptr::null(),
            rgba.as_mut_ptr().cast(),
            0,
            ptr::null_mut(),
        ) == 0
        {
            let e = p.error();
            (api.free)(&mut p);
            return Err(format!("Не удалось декодировать PNG: {e}"));
        }
        (api.free)(&mut p);
        Ok(Image {
            width: p.width,
            height: p.height,
            rgba,
        })
    }
}
pub fn encode(image: &Image) -> Result<Vec<u8>, String> {
    image.validate()?;
    unsafe {
        let api = api()?;
        let mut p = PngImage::empty();
        p.width = image.width;
        p.height = image.height;
        let mut size = 0usize;
        if (api.write)(
            &mut p,
            ptr::null_mut(),
            &mut size,
            0,
            image.rgba.as_ptr().cast(),
            0,
            ptr::null(),
        ) == 0
        {
            return Err(format!("Ошибка PNG: {}", p.error()));
        }
        if size > 220_000_000 {
            return Err("Результат PNG слишком большой".into());
        }
        let mut out = vec![0u8; size];
        if (api.write)(
            &mut p,
            out.as_mut_ptr().cast(),
            &mut size,
            0,
            image.rgba.as_ptr().cast(),
            0,
            ptr::null(),
        ) == 0
        {
            return Err(format!("Ошибка PNG: {}", p.error()));
        }
        out.truncate(size);
        Ok(out)
    }
}
pub fn save_new(path: &Path, image: &Image) -> Result<(), String> {
    let bytes = encode(image)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            format!("Не удалось создать новый файл (существующие файлы не перезаписываются): {e}")
        })?;
    if let Err(e) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
        return Err(format!("Не удалось сохранить PNG: {e}. Созданный файл может быть неполным; проверьте его вручную."));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_libpng_roundtrip_and_no_overwrite() {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("nexoracolor-png-{}-{id}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let p = dir.join("test.png");
        let im = Image {
            width: 2,
            height: 1,
            rgba: vec![40, 120, 200, 255, 255, 1, 2, 128],
        };
        save_new(&p, &im).unwrap();
        assert_eq!(load(&p).unwrap(), im);
        assert!(save_new(&p, &im).is_err());
        assert_eq!(load(&p).unwrap(), im);
        fs::remove_file(p).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
