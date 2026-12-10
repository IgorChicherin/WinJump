use winjump::{Config, Shortcut};

#[test]
fn every_default_binding_targets_the_matching_desktop() {
    let config = Config::parse("{}").unwrap();
    config.validate().unwrap();
    assert_eq!(config.jump_to.len(), 10);
    assert_eq!(config.move_window_to.len(), 10);
    for desktop in 1..=10 {
        let digit = desktop % 10;
        let jump = config
            .jump_to
            .iter()
            .find(|j| j.desktop == desktop)
            .unwrap();
        let moving = config
            .move_window_to
            .iter()
            .find(|m| m.desktop == desktop)
            .unwrap();
        assert_eq!(jump.shortcut.to_string(), format!("alt+d{digit}"));
        assert_eq!(moving.shortcut.to_string(), format!("alt+shift+d{digit}"));
        assert!(!moving.follow);
    }
}

#[test]
fn explicit_empty_bindings_disable_defaults() {
    let config = Config::parse(r#"{"jump-to":[],"move-window-to":[],"toggle-groups":[]}"#).unwrap();
    assert!(config.jump_to.is_empty());
    assert!(config.move_window_to.is_empty());
    assert!(config.toggle_groups.is_empty());
}

#[test]
fn original_nested_fields_and_missing_follow_are_accepted() {
    let config = Config::load_existing(
        r#"{
        "jump-to": [{"shortcut":"alt+d2","desktop":2}],
        "move-window-to": [{"Shortcut":"alt+shift+d2","Desktop":2}],
        "toggle-groups": [{"Shortcut":"ctrl+g","Desktops":[2,4]}],
        "jump-current-goes-to-last": false,
        "change-desktops-with-scroll": true,
        "scroll-invert-direction": true,
        "sticky-desktops": 10,
        "future-option": {"enabled":true}
    }"#,
    )
    .unwrap();
    assert_eq!(config.jump_to[0].desktop, 2);
    assert_eq!(config.move_window_to[0].desktop, 2);
    assert!(!config.move_window_to[0].follow);
    assert_eq!(config.toggle_groups[0].desktops, vec![2, 4]);
    assert!(!config.jump_current_goes_to_last);
    assert!(config.change_desktops_with_scroll);
    assert!(config.scroll_invert_direction);
    assert_eq!(config.sticky_desktops, 10);
}

#[test]
fn rejects_malformed_json_wrong_types_and_missing_required_fields() {
    for input in [
        "",
        "{",
        "null",
        "[]",
        r#"{"sticky-desktops":"3"}"#,
        r#"{"sticky-desktops":-1}"#,
        r#"{"sticky-desktops":1.5}"#,
        r#"{"jump-to":null}"#,
        r#"{"jump-current-goes-to-last":"true"}"#,
        r#"{"jump-to":[{"shortcut":"alt+a"}]}"#,
        r#"{"move-window-to":[{"desktop":1}]}"#,
        r#"{"toggle-groups":[{"shortcut":"ctrl+g"}]}"#,
    ] {
        let error = Config::parse(input).unwrap_err();
        assert!(
            error.contains("invalid .winjump configuration"),
            "{input}: {error}"
        );
    }
}

#[test]
fn rejects_invalid_desktop_and_group_boundaries() {
    for input in [
        r#"{"jump-to":[{"shortcut":"ctrl+a","desktop":0}]}"#,
        r#"{"move-window-to":[{"shortcut":"ctrl+a","desktop":0}]}"#,
        r#"{"toggle-groups":[{"shortcut":"ctrl+g","desktops":[]}]}"#,
        r#"{"toggle-groups":[{"shortcut":"ctrl+g","desktops":[1,0]}]}"#,
        r#"{"toggle-groups":[{"shortcut":"ctrl+g","desktops":[-1,2]}]}"#,
    ] {
        assert!(
            Config::parse(input).unwrap_err().contains("positive"),
            "{input}"
        );
    }
    for count in [0, 10] {
        assert_eq!(
            Config::parse(&format!(r#"{{"sticky-desktops":{count}}}"#))
                .unwrap()
                .sticky_desktops,
            count
        );
    }
    assert!(
        Config::parse(r#"{"sticky-desktops":11}"#)
            .unwrap_err()
            .contains("between 0 and 10")
    );
}

#[test]
fn rejects_shortcut_conflicts_across_action_types_and_defaults() {
    for input in [
        r#"{"toggle-groups":[{"shortcut":"ALT+D1","desktops":[1,2]}]}"#,
        r#"{"move-window-to":[{"shortcut":"alt+d1","desktop":2}]}"#,
        r#"{"jump-to":[],"toggle-groups":[{"shortcut":"CTRL+ALT+G","desktops":[1,2]}],"move-window-to":[{"shortcut":"alt+ctrl+g","desktop":2}]}"#,
        r#"{"toggle-groups":[{"shortcut":"ctrl+g","desktops":[1]},{"shortcut":"ctrl+g","desktops":[2]}]}"#,
    ] {
        assert!(
            Config::parse(input)
                .unwrap_err()
                .contains("duplicate shortcut"),
            "{input}"
        );
    }
}

#[test]
fn shortcut_case_and_modifier_order_are_canonical() {
    let first: Shortcut = "WIN+SHIFT+CTRL+ALT+F24".parse().unwrap();
    let second: Shortcut = "alt+ctrl+shift+win+f24".parse().unwrap();
    assert_eq!(first, second);
    assert_eq!(first.to_string(), "alt+ctrl+shift+win+f24");
    assert_eq!(first.to_string().parse::<Shortcut>().unwrap(), first);
}

#[test]
fn rejects_malformed_shortcuts_without_panicking() {
    for input in [
        "",
        "alt",
        "+a",
        "alt+",
        "alt++a",
        "meta+a",
        "alt+ALT+a",
        "alt+f0",
        "alt+f25",
        "alt+unknown",
        "alt+é",
        "alt+💥",
    ] {
        assert!(input.parse::<Shortcut>().is_err(), "{input}");
    }
}
