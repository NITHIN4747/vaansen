use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    #[default]
    Guide,
    DryRun,
    Drive,
    Background,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompanionState {
    #[default]
    Idle,
    Listening,
    Thinking,
    Guiding,
    Acting,
    AwaitingApproval,
    PausedPrivacy,
    Aborted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModifierKey {
    Ctrl,
    Shift,
    Alt,
    Super,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogicalPoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogicalRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl LogicalRect {
    #[must_use]
    pub fn contains(&self, point: LogicalPoint) -> bool {
        let max_x = self.x.saturating_add_unsigned(self.width);
        let max_y = self.y.saturating_add_unsigned(self.height);
        point.x >= self.x && point.x < max_x && point.y >= self.y && point.y < max_y
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowContext {
    pub window_id: Option<String>,
    pub wm_class: String,
    pub title: String,
    pub is_locked: bool,
    pub is_fullscreen: bool,
    pub frame_hash: Option<u64>,
    pub timestamp_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActionIntent {
    Annotate {
        target: LogicalPoint,
        label: String,
    },
    Reply {
        text: String,
    },
    Click {
        target: LogicalPoint,
        button: MouseButton,
        expected_frame_hash: Option<u64>,
        expected_window_id: Option<String>,
    },
    TypeText {
        text: String,
        sensitive: bool,
    },
    KeyChord {
        modifiers: Vec<ModifierKey>,
        key: String,
    },
    Shell {
        command: String,
    },
    Scroll {
        delta_x: i32,
        delta_y: i32,
    },
    OpenApp {
        app_id: String,
    },
    SwitchWorkspace {
        delta: i32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskTier {
    Safe,
    ApprovalRequired,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum SafetyVerdict {
    Allow,
    GuideOnly,
    RequireApproval { reason: String },
    Deny { reason: String },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatencyMetrics {
    pub vad_ms: u32,
    pub stt_ms: u32,
    pub route_ms: u32,
    pub llm_ttft_ms: u32,
    pub tts_first_audio_ms: u32,
    pub action_ms: u32,
}
