use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use winjump::{Config, config_file::load_or_create};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "winjump-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn config(&self) -> PathBuf {
        self.0.join(".winjump")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn missing_file_is_created_with_valid_defaults() {
    let temp = Temp::new();
    let path = temp.config();
    assert_eq!(load_or_create(&path).unwrap(), Config::defaults());
    let bytes = fs::read(&path).unwrap();
    assert_eq!(load_or_create(&path).unwrap(), Config::defaults());
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn existing_unknown_fields_and_formatting_remain_byte_identical() {
    let temp = Temp::new();
    let path = temp.config();
    let text = b"{\r\n  \"sticky-desktops\": 3, \"future\": [true, 42]\r\n}\r\n";
    fs::write(&path, text).unwrap();
    assert_eq!(load_or_create(&path).unwrap().sticky_desktops, 3);
    assert_eq!(fs::read(path).unwrap(), text);
}

#[test]
fn notepad_utf8_bom_is_accepted_and_preserved() {
    let temp = Temp::new();
    let path = temp.config();
    let text = "\u{feff}{\"sticky-desktops\":2}";
    fs::write(&path, text).unwrap();
    assert_eq!(load_or_create(&path).unwrap().sticky_desktops, 2);
    assert_eq!(fs::read_to_string(path).unwrap(), text);
}

#[test]
fn legacy_unicode_encodings_load_without_rewriting() {
    let temp = Temp::new();
    let path = temp.config();
    let text = "{\"sticky-desktops\":2,\"unknown\":\"💥\"}";
    for little in [false, true] {
        let mut utf16 = if little {
            vec![0xff, 0xfe]
        } else {
            vec![0xfe, 0xff]
        };
        for word in text.encode_utf16() {
            utf16.extend(if little {
                word.to_le_bytes()
            } else {
                word.to_be_bytes()
            });
        }
        let mut utf32 = if little {
            vec![0xff, 0xfe, 0, 0]
        } else {
            vec![0, 0, 0xfe, 0xff]
        };
        for ch in text.chars() {
            utf32.extend(if little {
                (ch as u32).to_le_bytes()
            } else {
                (ch as u32).to_be_bytes()
            });
        }
        for bytes in [utf16, utf32] {
            fs::write(&path, &bytes).unwrap();
            assert_eq!(load_or_create(&path).unwrap().sticky_desktops, 2);
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }
    for bytes in [
        vec![0xff, 0xfe, 1],
        vec![0xfe, 0xff, 0xd8, 0],
        vec![0, 0, 0xfe, 0xff, 0],
    ] {
        fs::write(&path, &bytes).unwrap();
        assert!(load_or_create(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn invalid_existing_file_is_reported_without_replacement() {
    let temp = Temp::new();
    let path = temp.config();
    let text = b"{ not valid JSON";
    fs::write(&path, text).unwrap();
    assert!(
        load_or_create(&path)
            .unwrap_err()
            .contains("invalid .winjump")
    );
    assert_eq!(fs::read(path).unwrap(), text);
}

#[test]
fn directory_or_missing_parent_is_reported_not_overwritten() {
    let temp = Temp::new();
    fs::create_dir(temp.config()).unwrap();
    assert!(load_or_create(&temp.config()).is_err());
    assert!(temp.config().is_dir());
    assert!(load_or_create(&temp.0.join("missing").join(".winjump")).is_err());
}
