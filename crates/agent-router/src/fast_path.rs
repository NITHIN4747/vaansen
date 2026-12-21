use agent_types::{ActionIntent, AgentMode};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FastPathAction {
    Abort,
    Pause,
    ToggleLocalOnly,
    SetMode(AgentMode),
    VolumeDelta(i32),
    ToggleMute,
    Intent(ActionIntent),
}

#[must_use]
pub fn match_fast_path(transcript: &str) -> Option<FastPathAction> {
    let norm = transcript
        .trim()
        .to_ascii_lowercase()
        .replace(['.', ',', '!', '?'], "");
    let norm = norm.trim();

    match norm {
        "stop" | "abort" | "cancel" => Some(FastPathAction::Abort),
        "pause" | "hold on" => Some(FastPathAction::Pause),
        "local only" | "pure local" => Some(FastPathAction::ToggleLocalOnly),
        "guide mode" => Some(FastPathAction::SetMode(AgentMode::Guide)),
        "dry run mode" | "dry-run mode" => Some(FastPathAction::SetMode(AgentMode::DryRun)),
        "drive mode" => Some(FastPathAction::SetMode(AgentMode::Drive)),
        "scroll down" => Some(FastPathAction::Intent(ActionIntent::Scroll {
            delta_x: 0,
            delta_y: -5,
        })),
        "scroll up" => Some(FastPathAction::Intent(ActionIntent::Scroll {
            delta_x: 0,
            delta_y: 5,
        })),
        "open terminal" => Some(FastPathAction::Intent(ActionIntent::OpenApp {
            app_id: "org.gnome.Ptyxis".to_owned(),
        })),
        "open files" => Some(FastPathAction::Intent(ActionIntent::OpenApp {
            app_id: "org.gnome.Nautilus".to_owned(),
        })),
        "open chrome" => Some(FastPathAction::Intent(ActionIntent::OpenApp {
            app_id: "google-chrome".to_owned(),
        })),
        "next workspace" => Some(FastPathAction::Intent(ActionIntent::SwitchWorkspace {
            delta: 1,
        })),
        "previous workspace" | "prev workspace" => {
            Some(FastPathAction::Intent(ActionIntent::SwitchWorkspace {
                delta: -1,
            }))
        }
        "mute" => Some(FastPathAction::ToggleMute),
        "volume up" => Some(FastPathAction::VolumeDelta(5)),
        "volume down" => Some(FastPathAction::VolumeDelta(-5)),
        _ => None,
    }
}

#[must_use]
pub fn normalize_app_id(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "files" | "file-manager" | "file-system" | "nautilus" => "org.gnome.Nautilus".to_owned(),
        "terminal" | "gnome-terminal" | "org.gnome.terminal" | "ptyxis" => {
            "org.gnome.Ptyxis".to_owned()
        }
        "chrome" | "google-chrome" => "google-chrome".to_owned(),
        other => other.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_deterministic_tier1_commands() {
        assert_eq!(match_fast_path("  Stop! "), Some(FastPathAction::Abort));
        assert_eq!(
            match_fast_path("guide mode"),
            Some(FastPathAction::SetMode(AgentMode::Guide))
        );
        assert_eq!(
            match_fast_path("scroll down"),
            Some(FastPathAction::Intent(ActionIntent::Scroll {
                delta_x: 0,
                delta_y: -5
            }))
        );
        assert_eq!(
            match_fast_path("next workspace"),
            Some(FastPathAction::Intent(ActionIntent::SwitchWorkspace {
                delta: 1
            }))
        );
        assert_eq!(match_fast_path("summarize this email"), None);
    }
}
