use winjump::desktop::{DesktopState, require_verified_windows_build};

#[test]
fn jump_without_history_keeps_requested_target() {
    let mut state = DesktopState::default();
    assert_eq!(state.jump_target(4, true), 4);
    state.observe(4);
    assert_eq!(state.jump_target(4, true), 4);
    assert_eq!(state.jump_target(2, true), 2);
}

#[test]
fn repeated_notifications_do_not_replace_previous_desktop() {
    let mut state = DesktopState::default();
    state.observe(0);
    state.observe(3);
    state.observe(3);
    state.observe(3);
    assert_eq!(state.jump_target(3, true), 0);
    assert_eq!(state.jump_target(3, false), 3);
    state.observe(0);
    assert_eq!(state.jump_target(0, true), 3);
}

#[test]
fn target_queries_do_not_change_history() {
    let mut state = DesktopState::default();
    state.observe(1);
    state.observe(4);
    assert_eq!(state.jump_target(2, true), 2);
    assert_eq!(state.jump_target(4, true), 1);
    assert_eq!(state.jump_target(4, true), 1);
}

#[test]
fn group_cycles_in_configured_order_and_wraps() {
    let mut state = DesktopState::default();
    let group = [5, 1, 8];
    for (current, next) in [(5, 1), (1, 8), (8, 5)] {
        state.observe(current);
        assert_eq!(state.cycle_group(&group), Some(next));
    }
}

#[test]
fn empty_singleton_and_nonmember_groups_are_safe() {
    let mut state = DesktopState::default();
    assert_eq!(state.cycle_group(&[2]), None);
    state.observe(2);
    assert_eq!(state.cycle_group(&[]), None);
    assert_eq!(state.cycle_group(&[2]), Some(2));
    assert_eq!(state.cycle_group(&[0, 1]), Some(1));
}

#[test]
fn unverified_builds_fail_closed_including_old_definition_and_future_builds() {
    // Only the deployment target may negotiate the pinned upstream interface.
    for (build, revision) in [(0, 0), (26100, 2605), (26300, 9975), (u32::MAX, u32::MAX)] {
        let error = require_verified_windows_build(build, revision).unwrap_err();
        assert!(
            error.contains("not verified") || error.contains("refusing COM calls"),
            "{build}.{revision}: {error}"
        );
    }
}
