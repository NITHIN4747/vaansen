use agent_types::{AgentMode, CompanionState, LogicalPoint, LogicalRect};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnnotationKind {
    SpotlightRing {
        target: LogicalRect,
        label: Option<String>,
    },
    FlyingReticle {
        from: LogicalPoint,
        to: LogicalPoint,
        duration_ms: u32,
    },
    StepCallout {
        step: u32,
        target: LogicalPoint,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum OverlayCommand {
    SetCompanionState {
        state: CompanionState,
        mode: AgentMode,
        vad_energy: f32,
        caption_user: Option<String>,
        caption_agent: Option<String>,
        elapsed_ms: Option<u32>,
    },
    ShowAnnotation {
        annotation: AnnotationKind,
    },
    ClearAnnotations,
    ShowApprovalCard {
        id: u64,
        verb: String,
        target_app: String,
        detail: String,
        reason: String,
        countdown_secs: u32,
    },
    HideApprovalCard {
        id: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Approved,
    Cancelled,
    TimedOut,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalResponse {
    pub id: u64,
    pub decision: ApprovalDecision,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_commands_roundtrip_json() {
        let cmd = OverlayCommand::SetCompanionState {
            state: CompanionState::Listening,
            mode: AgentMode::Guide,
            vad_energy: 0.42,
            caption_user: Some("open terminal".to_owned()),
            caption_agent: None,
            elapsed_ms: Some(18),
        };
        let encoded = serde_json::to_string(&cmd).expect("serialize");
        let decoded: OverlayCommand = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(cmd, decoded);

        let ann = OverlayCommand::ShowAnnotation {
            annotation: AnnotationKind::FlyingReticle {
                from: LogicalPoint { x: 100, y: 100 },
                to: LogicalPoint { x: 520, y: 340 },
                duration_ms: 150,
            },
        };
        let ann_json = serde_json::to_string(&ann).expect("serialize annotation");
        let ann_dec: OverlayCommand = serde_json::from_str(&ann_json).expect("deserialize");
        assert_eq!(ann, ann_dec);

        for decision in [
            ApprovalDecision::Approved,
            ApprovalDecision::Cancelled,
            ApprovalDecision::TimedOut,
        ] {
            let resp = ApprovalResponse { id: 7, decision };
            let raw = serde_json::to_string(&resp).expect("serialize approval");
            let dec: ApprovalResponse = serde_json::from_str(&raw).expect("deserialize approval");
            assert_eq!(resp, dec);
        }
    }
}
