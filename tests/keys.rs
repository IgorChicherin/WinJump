use winjump::{Config, Shortcut, key_code};

#[test]
fn common_winforms_key_codes_match_win32() {
    for (name, code) in [
        ("NumPad0", 0x60),
        ("NumPad9", 0x69),
        ("Add", 0x6b),
        ("Subtract", 0x6d),
        ("Multiply", 0x6a),
        ("Divide", 0x6f),
        ("Decimal", 0x6e),
        ("F1", 0x70),
        ("F24", 0x87),
        ("Oemplus", 0xbb),
        ("OemMinus", 0xbd),
        ("OemPeriod", 0xbe),
        ("Oemcomma", 0xbc),
        ("VolumeUp", 0xaf),
        ("MediaPlayPause", 0xb3),
        ("BrowserBack", 0xa6),
        ("PrintScreen", 0x2c),
        ("CapsLock", 0x14),
        ("Scroll", 0x91),
        ("Apps", 0x5d),
        ("Cancel", 0x03),
        ("KanaMode", 0x15),
        ("IMEConvert", 0x1c),
        ("LControlKey", 0xa2),
        ("ProcessKey", 0xe5),
        ("OemClear", 0xfe),
    ] {
        let shortcut: Shortcut = format!("ctrl+{name}").parse().unwrap();
        assert_eq!(key_code(&shortcut.key).unwrap().1, code, "{name}");
        assert_eq!(shortcut.to_string().parse::<Shortcut>().unwrap(), shortcut);
    }
}

#[test]
fn aliases_have_identical_identity_not_just_identical_key_codes() {
    for (alias, canonical) in [
        ("1", "d1"),
        ("Return", "Enter"),
        ("Prior", "PageUp"),
        ("Next", "PageDown"),
        ("Capital", "CapsLock"),
        ("Snapshot", "PrintScreen"),
        ("Oem1", "OemSemicolon"),
        ("Oem2", "OemQuestion"),
        ("Oem3", "Oemtilde"),
        ("Oem4", "OemOpenBrackets"),
        ("Oem5", "OemPipe"),
        ("Oem6", "OemCloseBrackets"),
        ("Oem7", "OemQuotes"),
        ("Oem102", "OemBackslash"),
        ("Backspace", "Back"),
        ("HangulMode", "KanaMode"),
        ("HanguelMode", "KanaMode"),
        ("KanjiMode", "HanjaMode"),
        ("IMEAceept", "IMEAccept"),
    ] {
        assert_eq!(
            format!("ctrl+{alias}").parse::<Shortcut>().unwrap(),
            format!("ctrl+{canonical}").parse::<Shortcut>().unwrap()
        );
        let text = format!(
            r#"{{"jump-to":[{{"shortcut":"ctrl+{alias}","desktop":1}},{{"shortcut":"ctrl+{canonical}","desktop":2}}]}}"#
        );
        assert!(
            Config::parse(&text)
                .unwrap_err()
                .contains("duplicate shortcut")
        );
    }
    assert_eq!(
        " Control + Windows + A ".parse::<Shortcut>().unwrap(),
        "ctrl+win+a".parse::<Shortcut>().unwrap()
    );
}

#[test]
fn rejects_keys_outside_supported_ranges() {
    for key in ["NumPad10", "NumPad-1", "F25", "D10", "Oem999", "None"] {
        assert!(format!("alt+{key}").parse::<Shortcut>().is_err(), "{key}");
    }
}
