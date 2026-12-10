pub mod config_file;
pub mod desktop;
mod keys;
pub use keys::key_code;

use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fmt, str::FromStr};

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct Shortcut {
    pub modifiers: Vec<String>,
    pub key: String,
}

impl FromStr for Shortcut {
    type Err = String;
    fn from_str(expression: &str) -> Result<Self, Self::Err> {
        let parts: Vec<_> = expression.split('+').collect();
        if parts.len() < 2 || parts.iter().any(|p| p.trim().is_empty()) {
            return Err(format!(
                "invalid shortcut '{expression}': expected modifiers and a key separated by '+'"
            ));
        }
        let mut modifiers = Vec::new();
        for part in &parts[..parts.len() - 1] {
            let m = match part.trim().to_ascii_lowercase().as_str() {
                "control" => "ctrl".to_string(),
                "windows" => "win".to_string(),
                other => other.to_string(),
            };
            if !["ctrl", "alt", "shift", "win"].contains(&m.as_str()) {
                return Err(format!("invalid shortcut modifier '{part}'"));
            }
            if modifiers.contains(&m) {
                return Err(format!("duplicate shortcut modifier '{part}'"));
            }
            modifiers.push(m);
        }
        let key = parts[parts.len() - 1].trim();
        let (normalized, _) =
            key_code(key).ok_or_else(|| format!("unsupported shortcut key '{key}'"))?;
        modifiers.sort();
        Ok(Self {
            modifiers,
            key: normalized,
        })
    }
}
impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}+{}", self.modifiers.join("+"), self.key)
    }
}
impl<'de> Deserialize<'de> for Shortcut {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}
impl Serialize for Shortcut {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct JumpTo {
    pub shortcut: Shortcut,
    pub desktop: u32,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct ToggleGroup {
    #[serde(alias = "Shortcut")]
    pub shortcut: Shortcut,
    #[serde(alias = "Desktops")]
    pub desktops: Vec<i32>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub struct MoveWindowTo {
    #[serde(alias = "Shortcut")]
    pub shortcut: Shortcut,
    #[serde(alias = "Desktop")]
    pub desktop: u32,
    #[serde(alias = "Follow", default)]
    pub follow: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Config {
    #[serde(rename = "move-window-to", default = "default_moves")]
    pub move_window_to: Vec<MoveWindowTo>,
    #[serde(rename = "toggle-groups", default)]
    pub toggle_groups: Vec<ToggleGroup>,
    #[serde(rename = "jump-to", default = "default_jumps")]
    pub jump_to: Vec<JumpTo>,
    #[serde(rename = "jump-current-goes-to-last", default = "yes")]
    pub jump_current_goes_to_last: bool,
    #[serde(rename = "change-desktops-with-scroll", default)]
    pub change_desktops_with_scroll: bool,
    #[serde(rename = "scroll-invert-direction", default)]
    pub scroll_invert_direction: bool,
    #[serde(rename = "sticky-desktops", default)]
    pub sticky_desktops: u32,
}
fn yes() -> bool {
    true
}
fn default_moves() -> Vec<MoveWindowTo> {
    Config::defaults().move_window_to
}
fn default_jumps() -> Vec<JumpTo> {
    Config::defaults().jump_to
}
impl Config {
    pub fn defaults() -> Self {
        let jump_to: Vec<_> = (0..10)
            .map(|i| JumpTo {
                shortcut: format!("alt+d{}", (i + 1) % 10).parse().unwrap(),
                desktop: i + 1,
            })
            .collect();
        let move_window_to = jump_to
            .iter()
            .map(|j| MoveWindowTo {
                shortcut: format!("alt+shift+d{}", j.desktop % 10).parse().unwrap(),
                desktop: j.desktop,
                follow: false,
            })
            .collect();
        Self {
            move_window_to,
            toggle_groups: vec![],
            jump_to,
            jump_current_goes_to_last: true,
            change_desktops_with_scroll: false,
            scroll_invert_direction: false,
            sticky_desktops: 0,
        }
    }
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if !text.trim_start().starts_with('{') {
            return Err("invalid .winjump configuration: expected a JSON object".into());
        }
        let c: Self = serde_json::from_str(text)
            .map_err(|e| format!("invalid .winjump configuration: {e}"))?;
        c.validate()?;
        Ok(c)
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.sticky_desktops > 10 {
            return Err("sticky-desktops must be between 0 and 10".into());
        }
        if self.jump_to.iter().any(|x| x.desktop == 0)
            || self.move_window_to.iter().any(|x| x.desktop == 0)
        {
            return Err("desktop numbers must be positive".into());
        }
        let mut seen = HashSet::new();
        for (kind, shortcuts) in [
            (
                "jump-to",
                self.jump_to
                    .iter()
                    .map(|x| (&x.shortcut, x.desktop as i64))
                    .collect::<Vec<_>>(),
            ),
            (
                "toggle-groups",
                self.toggle_groups
                    .iter()
                    .map(|x| (&x.shortcut, 1))
                    .collect(),
            ),
            (
                "move-window-to",
                self.move_window_to
                    .iter()
                    .map(|x| (&x.shortcut, x.desktop as i64))
                    .collect(),
            ),
        ] {
            for (s, n) in shortcuts {
                if !seen.insert(s.clone()) {
                    return Err(format!("duplicate shortcut '{}' in configuration", s));
                }
                if n <= 0 {
                    return Err(format!("{kind} desktop number must be positive"));
                }
            }
        }
        for g in &self.toggle_groups {
            if g.desktops.is_empty() || g.desktops.iter().any(|d| *d <= 0) {
                return Err("toggle-groups desktops must be positive and non-empty".into());
            }
        }
        Ok(())
    }
    pub fn load_existing(text: &str) -> Result<Self, String> {
        Self::parse(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_default_names_and_mappings() {
        let c = Config::defaults();
        assert_eq!(c.jump_to.len(), 10);
        assert_eq!(c.jump_to[9].desktop, 10);
        assert_eq!(c.jump_to[0].shortcut.to_string(), "alt+d1");
        assert_eq!(c.move_window_to[0].shortcut.to_string(), "alt+shift+d1");
        assert!(c.jump_current_goes_to_last);
        assert_eq!(c.sticky_desktops, 0);
    }
    #[test]
    fn names_and_shortcut_wire_format() {
        let c=Config::parse(r#"{"move-window-to":[{"shortcut":"alt+shift+d1","desktop":1,"follow":false}],"toggle-groups":[{"shortcut":"alt+w","desktops":[1,5,6]}],"jump-to":[{"shortcut":"alt+d1","desktop":1}],"jump-current-goes-to-last":false,"change-desktops-with-scroll":true,"scroll-invert-direction":true,"sticky-desktops":4}"#).unwrap();
        assert_eq!(c.toggle_groups[0].shortcut.to_string(), "alt+w");
        assert!(c.scroll_invert_direction);
    }
    #[test]
    fn rejects_invalid_values() {
        for text in [
            r#"{"sticky-desktops":11}"#,
            r#"{"jump-to":[{"shortcut":"nonsense","desktop":1}]}"#,
            r#"{"jump-to":[{"shortcut":"alt+a","desktop":0}]}"#,
        ] {
            assert!(Config::parse(text).is_err(), "{text}");
        }
    }
    #[test]
    fn missing_fields_preserve_default_bindings() {
        assert_eq!(Config::parse("{}").unwrap(), Config::defaults());
        assert!(
            Config::parse(r#"{"jump-to":[]}"#)
                .unwrap()
                .jump_to
                .is_empty()
        );
    }
    #[test]
    fn accepts_original_pascal_case_nested_fields() {
        let c = Config::parse(r#"{"move-window-to":[{"Shortcut":"alt+shift+d1","Desktop":1,"Follow":true}],"toggle-groups":[{"Shortcut":"ctrl+w","Desktops":[1,2]}]}"#).unwrap();
        assert!(c.move_window_to[0].follow);
        assert_eq!(c.toggle_groups[0].desktops, vec![1, 2]);
    }
    #[test]
    fn duplicate_modifiers_ignore_order() {
        assert!(Config::parse(r#"{"jump-to":[{"shortcut":"alt+ctrl+a","desktop":1},{"shortcut":"ctrl+alt+a","desktop":2}]}"#).is_err());
    }
    #[test]
    fn existing_config_is_never_rewritten() {
        let original = r#"{ "sticky-desktops": 3, "custom": true }"#;
        let before = original.to_string();
        let _ = Config::load_existing(original).unwrap();
        assert_eq!(original, before);
    }
}
