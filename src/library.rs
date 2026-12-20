//! References to user-owned LUT files. The originals are never copied or removed.
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub favorite: bool,
}
pub fn config_path() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| Path::new(p).is_absolute())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or("Не задан HOME для сохранения списка LUT")?;
    Ok(base.join("nexoracolor").join("luts.tsv"))
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || s.len() > 16384 || !s.is_ascii() {
        return None;
    }
    s.as_bytes()
        .chunks_exact(2)
        .map(|b| {
            std::str::from_utf8(b)
                .ok()
                .and_then(|s| u8::from_str_radix(s, 16).ok())
        })
        .collect()
}
pub fn load(path: &Path) -> Result<Vec<Entry>, String> {
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("Ошибка списка LUT: {e}")),
    };
    if m.file_type().is_symlink() || m.len() > 2_000_000 {
        return Err("Список LUT недоступен или слишком велик".into());
    }
    let data =
        fs::read_to_string(path).map_err(|e| format!("Не удалось прочитать список LUT: {e}"))?;
    let mut list = Vec::new();
    for (i, line) in data.lines().enumerate() {
        if i >= 1000 {
            return Err("В списке более 1000 LUT; запись отключена".into());
        }
        let Some((star, p)) = line.split_once('\t') else {
            return Err("Повреждён список LUT; запись отключена".into());
        };
        let Some(bytes) = unhex(p) else {
            return Err("Повреждён путь LUT; запись отключена".into());
        };
        let path = PathBuf::from(OsString::from_vec(bytes));
        if !path.is_absolute() || (star != "0" && star != "1") {
            return Err("Повреждён список LUT; запись отключена".into());
        }
        list.push(Entry {
            path,
            favorite: star == "1",
        });
    }
    Ok(list)
}
pub fn save(path: &Path, entries: &[Entry]) -> Result<(), String> {
    if entries.len() > 1000 {
        return Err("В списке не больше 1000 LUT".into());
    }
    let parent = path.parent().ok_or("Нет каталога настроек")?;
    fs::create_dir_all(parent).map_err(|e| format!("Не удалось создать каталог настроек: {e}"))?;
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("Отказ записи списка LUT через символическую ссылку".into());
    }
    let serial = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let temp = parent.join(format!(".luts-{}-{serial}.tmp", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| format!("Не удалось сохранить список LUT: {e}"))?;
        for entry in entries {
            writeln!(
                f,
                "{}\t{}",
                if entry.favorite { 1 } else { 0 },
                hex(entry.path.as_os_str().as_bytes())
            )
            .map_err(|e| e.to_string())?;
        }
        f.sync_all().map_err(|e| e.to_string())?;
        fs::rename(&temp, path).map_err(|e| format!("Не удалось обновить список LUT: {e}"))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persists_unicode_and_favorites_without_touching_lut() {
        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("nexoracolor-lib-{}-{t}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let lut = dir.join("цвет.cube");
        fs::write(&lut, "original").unwrap();
        let config = dir.join("config/list");
        let entries = vec![Entry {
            path: lut.clone(),
            favorite: true,
        }];
        save(&config, &entries).unwrap();
        assert_eq!(load(&config).unwrap(), entries);
        assert_eq!(fs::read_to_string(&lut).unwrap(), "original");
        fs::remove_dir_all(dir).unwrap();
    }
}
