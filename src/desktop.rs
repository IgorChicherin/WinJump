//! Pure dispatch policy. The native backend negotiates winvd's source-verified IID.

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DesktopCommand {
    Switch(usize),
    Move { desktop: usize, follow: bool },
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DesktopState {
    current: Option<usize>,
    previous: Option<usize>,
}

impl DesktopState {
    pub fn observe(&mut self, desktop: usize) {
        if self.current != Some(desktop) {
            self.previous = self.current;
            self.current = Some(desktop);
        }
    }

    /// Keep surviving desktop identities when Windows reorders or deletes desktops.
    pub fn remap(&mut self, mapping: &[Option<usize>]) {
        self.current = self.current.and_then(|i| mapping.get(i).copied().flatten());
        self.previous = self
            .previous
            .and_then(|i| mapping.get(i).copied().flatten());
    }

    pub fn jump_target(&self, requested: usize, goes_to_last: bool) -> usize {
        if goes_to_last && self.current == Some(requested) {
            self.previous.unwrap_or(requested)
        } else {
            requested
        }
    }

    pub fn cycle_group(&self, group: &[usize]) -> Option<usize> {
        let current = self.current?;
        if group.is_empty() {
            return None;
        }
        // Original WinJump starts at slot zero when outside the group, then advances.
        let at = group.iter().position(|&d| d == current).unwrap_or(0);
        Some(group[(at + 1) % group.len()])
    }
}

/// Limit initial deployment to the build checked by read-only IID negotiation.
/// Successful negotiation does not certify mutation or future Windows builds.
pub fn require_verified_windows_build(build: u32, revision: u32) -> Result<(), String> {
    if build == 26300 && revision == 9974 {
        Ok(())
    } else {
        Err(format!(
            "unsupported Windows build {build}.{revision}: this release targets 26300.9974 only; refusing COM calls"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_to_last_uses_prior_observation() {
        let mut state = DesktopState::default();
        state.observe(0);
        state.observe(2);
        assert_eq!(state.jump_target(2, true), 0);
        assert_eq!(state.jump_target(1, true), 1);
    }

    #[test]
    fn group_cycles_and_requires_membership() {
        let mut state = DesktopState::default();
        assert_eq!(state.cycle_group(&[]), None);
        state.observe(5);
        assert_eq!(state.cycle_group(&[1, 5, 6]), Some(6));
        state.observe(3);
        assert_eq!(state.cycle_group(&[1, 5, 6]), Some(5));
    }

    #[test]
    fn topology_changes_preserve_only_surviving_history() {
        let mut state = DesktopState::default();
        state.observe(0);
        state.observe(1);
        state.remap(&[Some(2), Some(0)]);
        assert_eq!(state.jump_target(0, true), 2);
        state.remap(&[Some(0), Some(1), None]);
        assert_eq!(state.jump_target(0, true), 0);
    }

    #[test]
    fn only_checked_build_is_allowed_to_negotiate() {
        assert!(require_verified_windows_build(26300, 9974).is_ok());
        assert!(require_verified_windows_build(26300, 9975).is_err());
    }
}
