use agent_safety::KillSwitchTracker;
use agent_types::{AgentMode, CompanionState};
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
pub struct CoreState {
    pub mode: AgentMode,
    pub companion: CompanionState,
    pub local_only: bool,
    kill_token: CancellationToken,
    kill_tracker: KillSwitchTracker,
}

impl CoreState {
    #[must_use]
    pub fn new(double_esc_window_ms: u64, pointer_threshold_px: i32) -> Self {
        Self {
            mode: AgentMode::Guide,
            companion: CompanionState::Idle,
            local_only: true,
            kill_token: CancellationToken::new(),
            kill_tracker: KillSwitchTracker::new(double_esc_window_ms, pointer_threshold_px),
        }
    }

    #[must_use]
    pub fn cancellation_token(&self) -> CancellationToken {
        self.kill_token.clone()
    }

    pub fn on_escape_key(&mut self, now_ms: u64) -> bool {
        if self.kill_tracker.on_escape_key(now_ms) {
            self.trigger_abort();
            true
        } else {
            false
        }
    }

    pub fn on_pointer_motion(&mut self, dx: i32, dy: i32) -> bool {
        if matches!(self.mode, AgentMode::Drive) && self.kill_tracker.on_pointer_motion(dx, dy) {
            self.trigger_abort();
            true
        } else {
            false
        }
    }

    pub fn trigger_abort(&mut self) {
        self.kill_token.cancel();
        self.kill_token = CancellationToken::new();
        self.mode = AgentMode::Guide;
        self.companion = CompanionState::Aborted;
    }

    pub fn on_bridge_disconnect(&mut self) {
        self.kill_token.cancel();
        self.kill_token = CancellationToken::new();
        self.mode = AgentMode::Guide;
        self.companion = CompanionState::PausedPrivacy;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn double_esc_aborts_drive_to_guide_under_15ms() {
        let mut state = CoreState::new(350, 12);
        state.mode = AgentMode::Drive;
        state.companion = CompanionState::Acting;
        let token = state.cancellation_token();

        let start = Instant::now();
        assert!(!state.on_escape_key(100));
        assert!(state.on_escape_key(250));
        let elapsed = start.elapsed();

        assert!(token.is_cancelled());
        assert_eq!(state.mode, AgentMode::Guide);
        assert_eq!(state.companion, CompanionState::Aborted);
        assert!(elapsed.as_millis() < 15, "abort took {elapsed:?}");
    }

    #[test]
    fn bridge_disconnect_fails_closed_to_paused_privacy() {
        let mut state = CoreState::new(350, 12);
        state.mode = AgentMode::Drive;
        let token = state.cancellation_token();

        state.on_bridge_disconnect();
        assert!(token.is_cancelled());
        assert_eq!(state.mode, AgentMode::Guide);
        assert_eq!(state.companion, CompanionState::PausedPrivacy);
    }
}
