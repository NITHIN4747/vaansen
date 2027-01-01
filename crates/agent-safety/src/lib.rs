use std::collections::HashSet;

use agent_types::{ActionIntent, AgentMode, LogicalRect, SafetyVerdict, WindowContext};
use regex::Regex;
use serde::Deserialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SafetyError {
    #[error("failed to parse blocklist TOML: {0}")]
    TomlParse(#[from] toml::de::Error),
    #[error("invalid regex in blocklist: {0}")]
    InvalidRegex(#[from] regex::Error),
}

#[derive(Debug, Deserialize)]
struct RawBlocklistConfig {
    windows: RawWindowsBlocklist,
    commands: RawCommandsBlocklist,
}

#[derive(Debug, Deserialize)]
struct RawWindowsBlocklist {
    blocked_wm_classes: Vec<String>,
    blocked_title_regexes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawCommandsBlocklist {
    approval_required_regexes: Vec<String>,
}

#[derive(Debug)]
pub struct SafetyPolicy {
    blocked_wm_classes: HashSet<String>,
    blocked_title_regexes: Vec<Regex>,
    approval_required_regexes: Vec<Regex>,
}

impl SafetyPolicy {
    pub fn from_toml(toml_str: &str) -> Result<Self, SafetyError> {
        let raw: RawBlocklistConfig = toml::from_str(toml_str)?;
        let blocked_wm_classes = raw
            .windows
            .blocked_wm_classes
            .into_iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();

        let blocked_title_regexes = raw
            .windows
            .blocked_title_regexes
            .iter()
            .map(|p| Regex::new(p))
            .collect::<Result<Vec<_>, _>>()?;

        let approval_required_regexes = raw
            .commands
            .approval_required_regexes
            .iter()
            .map(|p| Regex::new(p))
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Self {
            blocked_wm_classes,
            blocked_title_regexes,
            approval_required_regexes,
        })
    }

    #[must_use]
    pub fn is_window_sensitive(&self, window: &WindowContext) -> Option<&'static str> {
        if window.is_locked {
            return Some("session is locked");
        }
        let wm_lower = window.wm_class.trim().to_ascii_lowercase();
        if wm_lower.is_empty() {
            return Some("unknown active window (fail-closed)");
        }
        if self.blocked_wm_classes.contains(&wm_lower) {
            return Some("blocked sensitive window class");
        }
        if self
            .blocked_title_regexes
            .iter()
            .any(|re| re.is_match(&window.title))
        {
            return Some("blocked sensitive window title");
        }
        None
    }

    #[must_use]
    pub fn evaluate(
        &self,
        mode: AgentMode,
        window: &WindowContext,
        screen_bounds: &[LogicalRect],
        intent: &ActionIntent,
    ) -> SafetyVerdict {
        if let Some(reason) = self.is_window_sensitive(window) {
            return SafetyVerdict::Deny {
                reason: reason.to_owned(),
            };
        }

        if let Some(target) = match intent {
            ActionIntent::Annotate { target, .. } | ActionIntent::Click { target, .. } => {
                Some(*target)
            }
            _ => None,
        } && !screen_bounds.is_empty()
            && !screen_bounds.iter().any(|rect| rect.contains(target))
        {
            return SafetyVerdict::Deny {
                reason: format!("target ({}, {}) out of screen bounds", target.x, target.y),
            };
        }

        if let ActionIntent::Click {
            expected_frame_hash,
            expected_window_id,
            ..
        } = intent
        {
            if let Some(expected) = expected_frame_hash
                && window.frame_hash != Some(*expected)
            {
                return SafetyVerdict::Deny {
                    reason: "stale frame hash mismatch before input dispatch".to_owned(),
                };
            }
            if let Some(expected_id) = expected_window_id
                && window.window_id.as_deref() != Some(expected_id.as_str())
            {
                return SafetyVerdict::Deny {
                    reason: "focused window_id changed before input dispatch".to_owned(),
                };
            }
        }

        if matches!(mode, AgentMode::Guide | AgentMode::DryRun) {
            return match intent {
                ActionIntent::Annotate { .. } | ActionIntent::Reply { .. } => SafetyVerdict::Allow,
                _ => SafetyVerdict::GuideOnly,
            };
        }

        match intent {
            ActionIntent::TypeText {
                sensitive: true, ..
            } => SafetyVerdict::RequireApproval {
                reason: "sensitive text input requires explicit confirmation".to_owned(),
            },
            ActionIntent::Shell { command } => {
                if self
                    .approval_required_regexes
                    .iter()
                    .any(|re| re.is_match(command))
                {
                    SafetyVerdict::RequireApproval {
                        reason: "shell command matches high-risk policy".to_owned(),
                    }
                } else {
                    SafetyVerdict::RequireApproval {
                        reason: "shell execution requires approval in v1.0".to_owned(),
                    }
                }
            }
            _ => SafetyVerdict::Allow,
        }
    }
}

#[derive(Debug)]
pub struct KillSwitchTracker {
    double_esc_window_ms: u64,
    pointer_threshold_px: i32,
    last_esc_ms: Option<u64>,
}

impl KillSwitchTracker {
    #[must_use]
    pub fn new(double_esc_window_ms: u64, pointer_threshold_px: i32) -> Self {
        Self {
            double_esc_window_ms,
            pointer_threshold_px: pointer_threshold_px.max(1),
            last_esc_ms: None,
        }
    }

    pub fn on_escape_key(&mut self, now_ms: u64) -> bool {
        let triggered = self
            .last_esc_ms
            .is_some_and(|prev| now_ms.saturating_sub(prev) <= self.double_esc_window_ms);
        if triggered {
            self.last_esc_ms = None;
        } else {
            self.last_esc_ms = Some(now_ms);
        }
        triggered
    }

    #[must_use]
    pub fn on_pointer_motion(&self, dx: i32, dy: i32) -> bool {
        dx.saturating_abs() >= self.pointer_threshold_px
            || dy.saturating_abs() >= self.pointer_threshold_px
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_types::{LogicalPoint, MouseButton};

    const SAMPLE_BLOCKLIST: &str = include_str!("../../../config/blocklist.toml");

    fn active_editor_window() -> WindowContext {
        WindowContext {
            window_id: Some("win-1".to_owned()),
            wm_class: "code".to_owned(),
            title: "main.rs - vaansen".to_owned(),
            is_locked: false,
            is_fullscreen: false,
            frame_hash: Some(42),
            timestamp_ms: 1000,
        }
    }

    fn default_bounds() -> Vec<LogicalRect> {
        vec![LogicalRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1200,
        }]
    }

    #[test]
    fn fail_closed_on_unknown_window_and_lock_screen() {
        let policy = SafetyPolicy::from_toml(SAMPLE_BLOCKLIST).expect("valid blocklist");
        let unknown = WindowContext::default();
        let click = ActionIntent::Click {
            target: LogicalPoint { x: 100, y: 100 },
            button: MouseButton::Left,
            expected_frame_hash: None,
            expected_window_id: None,
        };
        assert!(matches!(
            policy.evaluate(AgentMode::Drive, &unknown, &default_bounds(), &click),
            SafetyVerdict::Deny { .. }
        ));

        let mut locked = active_editor_window();
        locked.is_locked = true;
        assert!(matches!(
            policy.evaluate(AgentMode::Drive, &locked, &default_bounds(), &click),
            SafetyVerdict::Deny { .. }
        ));
    }

    #[test]
    fn blocks_password_managers_and_sudo_titles() {
        let policy = SafetyPolicy::from_toml(SAMPLE_BLOCKLIST).expect("valid blocklist");
        let mut bw = active_editor_window();
        bw.wm_class = "Bitwarden".to_owned();
        assert!(policy.is_window_sensitive(&bw).is_some());

        let mut term = active_editor_window();
        term.title = "sudo-rs apt upgrade".to_owned();
        assert!(policy.is_window_sensitive(&term).is_some());
    }

    #[test]
    fn guide_mode_converts_click_to_guide_only() {
        let policy = SafetyPolicy::from_toml(SAMPLE_BLOCKLIST).expect("valid blocklist");
        let click = ActionIntent::Click {
            target: LogicalPoint { x: 200, y: 300 },
            button: MouseButton::Left,
            expected_frame_hash: Some(42),
            expected_window_id: Some("win-1".to_owned()),
        };
        assert_eq!(
            policy.evaluate(
                AgentMode::Guide,
                &active_editor_window(),
                &default_bounds(),
                &click
            ),
            SafetyVerdict::GuideOnly
        );
    }

    #[test]
    fn drive_mode_enforces_bounds_and_stale_frame_hash() {
        let policy = SafetyPolicy::from_toml(SAMPLE_BLOCKLIST).expect("valid blocklist");
        let valid_click = ActionIntent::Click {
            target: LogicalPoint { x: 200, y: 300 },
            button: MouseButton::Left,
            expected_frame_hash: Some(42),
            expected_window_id: Some("win-1".to_owned()),
        };
        assert_eq!(
            policy.evaluate(
                AgentMode::Drive,
                &active_editor_window(),
                &default_bounds(),
                &valid_click
            ),
            SafetyVerdict::Allow
        );

        let mismatched_win_click = ActionIntent::Click {
            target: LogicalPoint { x: 200, y: 300 },
            button: MouseButton::Left,
            expected_frame_hash: Some(42),
            expected_window_id: Some("win-2".to_owned()),
        };
        assert!(matches!(
            policy.evaluate(
                AgentMode::Drive,
                &active_editor_window(),
                &default_bounds(),
                &mismatched_win_click
            ),
            SafetyVerdict::Deny { .. }
        ));

        let stale_click = ActionIntent::Click {
            target: LogicalPoint { x: 200, y: 300 },
            button: MouseButton::Left,
            expected_frame_hash: Some(99),
            expected_window_id: Some("win-1".to_owned()),
        };
        assert!(matches!(
            policy.evaluate(
                AgentMode::Drive,
                &active_editor_window(),
                &default_bounds(),
                &stale_click
            ),
            SafetyVerdict::Deny { .. }
        ));

        let oob_click = ActionIntent::Click {
            target: LogicalPoint { x: 2500, y: 300 },
            button: MouseButton::Left,
            expected_frame_hash: Some(42),
            expected_window_id: Some("win-1".to_owned()),
        };
        assert!(matches!(
            policy.evaluate(
                AgentMode::Drive,
                &active_editor_window(),
                &default_bounds(),
                &oob_click
            ),
            SafetyVerdict::Deny { .. }
        ));
    }

    #[test]
    fn shell_commands_require_approval() {
        let policy = SafetyPolicy::from_toml(SAMPLE_BLOCKLIST).expect("valid blocklist");
        let cmd = ActionIntent::Shell {
            command: "rm -rf /tmp/test".to_owned(),
        };
        assert!(matches!(
            policy.evaluate(
                AgentMode::Drive,
                &active_editor_window(),
                &default_bounds(),
                &cmd
            ),
            SafetyVerdict::RequireApproval { .. }
        ));
    }

    #[test]
    fn kill_switch_double_esc_and_pointer_delta() {
        let mut ks = KillSwitchTracker::new(350, 12);
        assert!(!ks.on_escape_key(1000));
        assert!(ks.on_escape_key(1250));
        assert!(!ks.on_escape_key(2000));
        assert!(!ks.on_escape_key(2500));

        assert!(!ks.on_pointer_motion(5, -11));
        assert!(ks.on_pointer_motion(12, 0));
        assert!(ks.on_pointer_motion(0, -15));
    }
}
