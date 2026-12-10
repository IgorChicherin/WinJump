use crate::Config;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
};

/// Never truncate or migrate an existing configuration, including on parse failure.
pub fn load_or_create(path: &Path) -> Result<Config, String> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            let text =
                serde_json::to_string_pretty(&Config::defaults()).map_err(|e| e.to_string())?;
            file.write_all(text.as_bytes())
                .and_then(|_| file.sync_all())
                .map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("Cannot create {}: {e}", path.display())),
    }
    let bytes = fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let text = decode(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Config::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

// Match File.ReadAllText BOM detection without rewriting existing user files.
fn decode(bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(&[0xff, 0xfe, 0, 0]) || bytes.starts_with(&[0, 0, 0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        let bytes = &bytes[4..];
        if !bytes.len().is_multiple_of(4) {
            return Err("Invalid UTF-32 configuration".into());
        }
        return bytes
            .chunks_exact(4)
            .map(|c| {
                let word = [c[0], c[1], c[2], c[3]];
                char::from_u32(if little {
                    u32::from_le_bytes(word)
                } else {
                    u32::from_be_bytes(word)
                })
                .ok_or_else(|| "Invalid UTF-32 configuration".into())
            })
            .collect();
    }
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        let bytes = &bytes[2..];
        if !bytes.len().is_multiple_of(2) {
            return Err("Invalid UTF-16 configuration".into());
        }
        let words: Vec<_> = bytes
            .chunks_exact(2)
            .map(|c| {
                if little {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        return String::from_utf16(&words)
            .map_err(|e| format!("Invalid UTF-16 configuration: {e}"));
    }
    String::from_utf8(
        bytes
            .strip_prefix(&[0xef, 0xbb, 0xbf])
            .unwrap_or(bytes)
            .to_vec(),
    )
    .map_err(|e| format!("Invalid UTF-8 configuration: {e}"))
}
