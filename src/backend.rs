use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::Duration,
};
use winjump::{Config, desktop::DesktopState};

#[derive(Clone)]
pub enum Action {
    Jump(usize),
    Group(Vec<usize>),
    Move { desktop: usize, follow: bool },
    Scroll(i32),
}
pub enum Request {
    Configure(Config),
    Act(Action, usize),
}
pub enum Update {
    Current(usize),
    Unavailable(String),
    Error(String),
}

pub fn snapshot() -> Result<(Vec<winvd::Desktop>, usize), String> {
    let desktops = winvd::get_desktops().map_err(|e| format!("Desktop enumeration: {e:?}"))?;
    let current = winvd::get_current_desktop()
        .and_then(|d| d.get_id())
        .map_err(|e| format!("Current desktop: {e:?}"))?;
    let at = desktops
        .iter()
        .position(|d| d.get_id().ok() == Some(current))
        .ok_or("Current desktop is absent from enumeration; shell may be restarting")?;
    if desktops.len()
        != winvd::get_desktop_count().map_err(|e| format!("Desktop count: {e:?}"))? as usize
    {
        return Err("Desktop list changed during refresh".into());
    }
    Ok((desktops, at))
}

pub fn start(
    config: Config,
) -> (
    SyncSender<Request>,
    Receiver<Update>,
    thread::JoinHandle<()>,
) {
    let (tx, rx) = mpsc::sync_channel(32);
    let (updates, events) = mpsc::channel();
    let _ = tx.try_send(Request::Configure(config.clone()));
    let handle = thread::spawn(move || {
        let (notification_tx, notifications) = mpsc::channel::<winvd::DesktopEvent>();
        let _listener = winvd::listen_desktop_events(notification_tx).ok();
        let mut config = config;
        let mut state = DesktopState::default();
        let mut identities = Vec::new();
        let mut sticky_pending = true;
        let mut last_status = None;
        let mut changes = Vec::new();
        'worker: loop {
            let request = match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(request) => Some(request),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            if let Some(Request::Configure(new)) = &request {
                config = new.clone();
                sticky_pending = true;
            }
            changes.extend(notifications.try_iter());
            let (mut desktops, mut current) = match snapshot() {
                Ok(value) => value,
                Err(error) => {
                    if last_status != Some(usize::MAX) {
                        let _ = updates.send(Update::Unavailable(error));
                        last_status = Some(usize::MAX);
                    }
                    continue;
                }
            };
            // No outer mutation retry: winvd may already have retried an ambiguous creation.
            if sticky_pending {
                sticky_pending = false;
                while desktops.len() < config.sticky_desktops as usize {
                    let before = desktops.len();
                    if let Err(error) = winvd::create_desktop() {
                        let _ = updates.send(Update::Error(format!("Sticky desktop creation stopped: {error:?}. Reload config to retry after checking Task View.")));
                        continue 'worker;
                    }
                    match snapshot() {
                        Ok((list, at)) if list.len() > before => {
                            desktops = list;
                            current = at;
                        }
                        _ => {
                            let _ = updates.send(Update::Error(
                                "Sticky creation could not be confirmed; stopped without retrying."
                                    .into(),
                            ));
                            continue 'worker;
                        }
                    }
                }
            }
            let ids: Vec<_> = desktops.iter().filter_map(|d| d.get_id().ok()).collect();
            if ids != identities {
                let mapping: Vec<_> = identities
                    .iter()
                    .map(|id| ids.iter().position(|new| new == id))
                    .collect();
                state.remap(&mapping);
                identities = ids;
            }
            // Drain only after a coherent refresh: failed reads must not lose history.
            for event in changes.drain(..) {
                if let winvd::DesktopEvent::DesktopChanged { old, new } = event {
                    for desktop in [old, new] {
                        if let Ok(id) = desktop.get_id()
                            && let Some(index) = identities.iter().position(|known| *known == id)
                        {
                            state.observe(index);
                        }
                    }
                }
            }
            state.observe(current);
            if last_status != Some(current) {
                let _ = updates.send(Update::Current(current));
                last_status = Some(current);
            }
            if let Some(Request::Act(action, hwnd)) = request {
                let result = execute(action, hwnd, &config, &state, &desktops, current);
                if let Err(error) = result {
                    let _ = updates.send(Update::Error(error));
                }
                if let Ok((_, current)) = snapshot() {
                    state.observe(current);
                    let _ = updates.send(Update::Current(current));
                    last_status = Some(current);
                }
            }
        }
    });
    (tx, events, handle)
}

fn execute(
    action: Action,
    hwnd: usize,
    config: &Config,
    state: &DesktopState,
    desktops: &[winvd::Desktop],
    current: usize,
) -> Result<(), String> {
    let Some((target, moving)) = action_target(action, config, state, current) else {
        return Ok(());
    };
    let Some(desktop) = desktops.get(target).copied() else {
        return Ok(());
    };
    let foreground = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    let input = last_input();
    if let Some(follow) = moving {
        if hwnd == 0 {
            return Err("No foreground window to move.".into());
        }
        winvd::move_window_to_desktop(desktop, &windows::Win32::Foundation::HWND(hwnd as *mut _))
            .map_err(|e| format!("Could not move foreground window: {e:?}"))?;
        if !follow {
            return Ok(());
        }
    }
    if current != target {
        winvd::switch_desktop(desktop).map_err(|e| format!("Could not switch desktop: {e:?}"))?;
        if hwnd == 0 || hwnd == foreground as usize {
            focus_destination(desktop, foreground, input)?;
        }
    }
    Ok(())
}

fn last_input() -> Option<u32> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    (unsafe { GetLastInputInfo(&mut info) } != 0).then_some(info.dwTime)
}

fn focus_destination(
    desktop: winvd::Desktop,
    previous: windows_sys::Win32::Foundation::HWND,
    input: Option<u32>,
) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*,
    };
    unsafe extern "system" fn collect(
        hwnd: windows_sys::Win32::Foundation::HWND,
        data: isize,
    ) -> i32 {
        if unsafe {
            IsWindowVisible(hwnd) != 0
                && IsIconic(hwnd) == 0
                && IsWindowEnabled(hwnd) != 0
                && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE == 0
        } {
            unsafe { &mut *(data as *mut Vec<HWND>) }.push(HWND(hwnd));
        }
        1
    }
    let id = desktop
        .get_id()
        .map_err(|e| format!("Destination desktop: {e:?}"))?;
    let belongs = |hwnd| {
        winvd::get_desktop_by_window(hwnd)
            .and_then(|d| d.get_id())
            .ok()
            == Some(id)
    };
    let mut windows: Vec<HWND> = Vec::new();
    unsafe {
        EnumWindows(Some(collect), &mut windows as *mut _ as isize);
    }
    // Empty/minimized destinations focus the shell, without restoring an application.
    let target = windows
        .into_iter()
        .find(|&hwnd| belongs(hwnd))
        .unwrap_or_else(|| HWND(unsafe { GetShellWindow() }));
    let foreground = unsafe { GetForegroundWindow() };
    // Never retry activation: a later input, foreground change or desktop switch wins.
    if !focus_is_current(input, last_input(), previous as usize, foreground as usize)
        || winvd::get_current_desktop().and_then(|d| d.get_id()).ok() != Some(id)
        || (!foreground.is_null() && belongs(HWND(foreground)))
    {
        return Ok(());
    }
    if target.0.is_null() || unsafe { SetForegroundWindow(target.0) } == 0 {
        return Err("Desktop switched, but Windows refused foreground activation.".into());
    }
    Ok(())
}

fn focus_is_current(
    input: Option<u32>,
    latest: Option<u32>,
    previous: usize,
    foreground: usize,
) -> bool {
    input.is_some() && input == latest && (foreground == 0 || foreground == previous)
}

fn action_target(
    action: Action,
    config: &Config,
    state: &DesktopState,
    current: usize,
) -> Option<(usize, Option<bool>)> {
    Some(match action {
        Action::Jump(index) => (
            state.jump_target(index, config.jump_current_goes_to_last),
            None,
        ),
        Action::Group(group) => (state.cycle_group(&group).unwrap_or(current), None),
        Action::Scroll(delta) => {
            let delta = if config.scroll_invert_direction {
                -delta
            } else {
                delta
            };
            let target = current.checked_add_signed(delta as isize)?;
            (target, None)
        }
        Action::Move { desktop, follow } => (desktop, Some(follow)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_yields_to_new_input_or_foreground() {
        assert!(focus_is_current(Some(10), Some(10), 1, 1));
        assert!(focus_is_current(Some(10), Some(10), 1, 0));
        assert!(!focus_is_current(Some(10), Some(11), 1, 1));
        assert!(!focus_is_current(Some(10), Some(9), 1, 1));
        assert!(!focus_is_current(Some(10), Some(10), 1, 2));
        assert!(!focus_is_current(None, None, 1, 1));
    }

    #[test]
    fn action_policy_preserves_jump_group_and_move_semantics() {
        let mut state = DesktopState::default();
        state.observe(0);
        state.observe(2);
        let config = Config::defaults();
        assert_eq!(
            action_target(Action::Jump(2), &config, &state, 2),
            Some((0, None))
        );
        assert_eq!(
            action_target(Action::Group(vec![0, 4]), &config, &state, 2),
            Some((4, None))
        );
        for follow in [false, true] {
            assert_eq!(
                action_target(Action::Move { desktop: 2, follow }, &config, &state, 2),
                Some((2, Some(follow)))
            );
        }
    }

    #[test]
    fn scroll_direction_inversion_and_boundaries() {
        let state = DesktopState::default();
        let mut config = Config::defaults();
        assert_eq!(action_target(Action::Scroll(-1), &config, &state, 0), None);
        assert_eq!(
            action_target(Action::Scroll(1), &config, &state, 0),
            Some((1, None))
        );
        config.scroll_invert_direction = true;
        assert_eq!(action_target(Action::Scroll(1), &config, &state, 0), None);
        assert_eq!(
            action_target(Action::Scroll(-1), &config, &state, 0),
            Some((1, None))
        );
    }

    #[test]
    fn nonexistent_targets_do_not_call_com() {
        for action in [
            Action::Jump(100),
            Action::Move {
                desktop: 100,
                follow: true,
            },
            Action::Scroll(1),
        ] {
            assert!(
                execute(
                    action,
                    0,
                    &Config::defaults(),
                    &DesktopState::default(),
                    &[],
                    0
                )
                .is_ok()
            );
        }
    }
}
