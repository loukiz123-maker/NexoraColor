//! Copy libmpv's observed track-list before the next mpv_wait_event call.
use crate::ffi::{MpvNode, MpvNodeList};
use std::ffi::CStr;
use std::slice;

const STRING: i32 = 1;
const FLAG: i32 = 3;
const INT64: i32 = 4;
const ARRAY: i32 = 7;
const MAP: i32 = 8;
const MAX_TRACKS: usize = 256;
const MAX_FIELDS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Audio,
    Subtitle,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub kind: Kind,
    pub id: i64,
    pub language: String,
    pub title: String,
    pub selected: bool,
}
impl Track {
    pub fn label(&self) -> String {
        let mut label = format!(
            "{} · {}",
            self.id,
            if self.language.is_empty() {
                "без языка"
            } else {
                &self.language
            }
        );
        if !self.title.is_empty() {
            label.push_str(" · ");
            label.push_str(&self.title);
        }
        label
    }
}

// SAFETY: caller must pass a valid mpv node and copy its contents before
// the next mpv_wait_event. mpv guarantees valid list/string pointers.
pub unsafe fn copy_track_list(node: *const MpvNode) -> Vec<Track> {
    if node.is_null() || (*node).format != ARRAY {
        return Vec::new();
    }
    let array = (*node).value.list;
    let Some(values) = list_values(array, MAX_TRACKS) else {
        return Vec::new();
    };
    values.iter().filter_map(|node| copy_track(node)).collect()
}
unsafe fn list_values<'a>(list: *const MpvNodeList, max: usize) -> Option<&'a [MpvNode]> {
    if list.is_null() || (*list).num < 0 {
        return None;
    }
    let count = ((*list).num as usize).min(max);
    if count == 0 {
        return Some(&[]);
    }
    if (*list).values.is_null() {
        return None;
    }
    Some(slice::from_raw_parts((*list).values, count))
}
unsafe fn safe_text(node: &MpvNode) -> String {
    if node.format != STRING || node.value.string.is_null() {
        return String::new();
    }
    CStr::from_ptr(node.value.string)
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(120)
        .collect()
}
unsafe fn copy_track(node: &MpvNode) -> Option<Track> {
    if node.format != MAP || node.value.list.is_null() {
        return None;
    }
    let list = node.value.list;
    let values = list_values(list, MAX_FIELDS)?;
    if !values.is_empty() && (*list).keys.is_null() {
        return None;
    }
    let keys = if values.is_empty() {
        &[][..]
    } else {
        slice::from_raw_parts((*list).keys, values.len())
    };
    let mut kind = None;
    let mut id = None;
    let mut language = String::new();
    let mut title = String::new();
    let mut selected = false;
    for (key, value) in keys.iter().zip(values) {
        if key.is_null() {
            continue;
        }
        match CStr::from_ptr(*key).to_bytes() {
            b"type" => match safe_text(value).as_str() {
                "audio" => kind = Some(Kind::Audio),
                "sub" => kind = Some(Kind::Subtitle),
                _ => {}
            },
            b"id" if value.format == INT64 && value.value.int64 > 0 => id = Some(value.value.int64),
            b"lang" => language = safe_text(value),
            b"title" => title = safe_text(value),
            b"selected" if value.format == FLAG => selected = value.value.flag != 0,
            _ => {}
        }
    }
    Some(Track {
        kind: kind?,
        id: id?,
        language,
        title,
        selected,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi::{MpvNode, MpvNodeList, MpvNodeValue};
    use std::ptr;
    #[test]
    fn copies_audio_and_subtitle_fields() {
        unsafe {
            let mut keys = [
                c"type".as_ptr() as *mut _,
                c"id".as_ptr() as *mut _,
                c"lang".as_ptr() as *mut _,
                c"title".as_ptr() as *mut _,
                c"selected".as_ptr() as *mut _,
            ];
            let mut fields = [
                MpvNode {
                    value: MpvNodeValue {
                        string: c"audio".as_ptr() as *mut _,
                    },
                    format: STRING,
                },
                MpvNode {
                    value: MpvNodeValue { int64: 3 },
                    format: INT64,
                },
                MpvNode {
                    value: MpvNodeValue {
                        string: c"kk".as_ptr() as *mut _,
                    },
                    format: STRING,
                },
                MpvNode {
                    value: MpvNodeValue {
                        string: c"Қазақша".as_ptr() as *mut _,
                    },
                    format: STRING,
                },
                MpvNode {
                    value: MpvNodeValue { flag: 1 },
                    format: FLAG,
                },
            ];
            let mut map = MpvNodeList {
                num: 5,
                values: fields.as_mut_ptr(),
                keys: keys.as_mut_ptr(),
            };
            let mut value = [MpvNode {
                value: MpvNodeValue { list: &mut map },
                format: MAP,
            }];
            let mut array = MpvNodeList {
                num: 1,
                values: value.as_mut_ptr(),
                keys: ptr::null_mut(),
            };
            let node = MpvNode {
                value: MpvNodeValue { list: &mut array },
                format: ARRAY,
            };
            let copied = copy_track_list(&node);
            fields[1].value.int64 = 99;
            assert_eq!(
                copied,
                vec![Track {
                    kind: Kind::Audio,
                    id: 3,
                    language: "kk".into(),
                    title: "Қазақша".into(),
                    selected: true
                }]
            );
            assert_eq!(copied[0].label(), "3 · kk · Қазақша");
            fields[0].value.string = c"sub".as_ptr() as *mut _;
            assert_eq!(copy_track_list(&node)[0].kind, Kind::Subtitle);
            fields[0].value.string = c"video".as_ptr() as *mut _;
            assert!(copy_track_list(&node).is_empty());
        }
    }
    #[test]
    fn handles_empty_and_invalid_nodes() {
        unsafe {
            assert!(copy_track_list(ptr::null()).is_empty());
            let mut bad = MpvNodeList {
                num: -1,
                values: ptr::null_mut(),
                keys: ptr::null_mut(),
            };
            let node = MpvNode {
                value: MpvNodeValue { list: &mut bad },
                format: ARRAY,
            };
            assert!(copy_track_list(&node).is_empty());
            bad.num = 1;
            assert!(copy_track_list(&node).is_empty());
        }
    }
}
