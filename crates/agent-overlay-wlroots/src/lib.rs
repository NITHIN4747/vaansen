use agent_overlay_ipc::OverlayCommand;
use agent_types::{AgentMode, CompanionState};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerShellSurfaceState {
    pub click_through: bool,
    pub state: CompanionState,
    pub mode: AgentMode,
    pub caption: String,
    pub approval_visible: bool,
}

impl Default for LayerShellSurfaceState {
    fn default() -> Self {
        Self {
            click_through: true,
            state: CompanionState::Idle,
            mode: AgentMode::Guide,
            caption: String::new(),
            approval_visible: false,
        }
    }
}

impl LayerShellSurfaceState {
    pub fn apply(&mut self, cmd: &OverlayCommand) {
        match cmd {
            OverlayCommand::SetCompanionState {
                state,
                mode,
                caption_agent,
                caption_user,
                ..
            } => {
                self.state = *state;
                self.mode = *mode;
                self.caption = caption_agent
                    .as_deref()
                    .or(caption_user.as_deref())
                    .unwrap_or("")
                    .to_owned();
            }
            OverlayCommand::ShowApprovalCard { .. } => {
                self.approval_visible = true;
                self.click_through = false;
            }
            OverlayCommand::HideApprovalCard { .. } => {
                self.approval_visible = false;
                self.click_through = true;
            }
            OverlayCommand::ShowAnnotation { .. } | OverlayCommand::ClearAnnotations => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_card_toggles_click_through_region() {
        let mut surface = LayerShellSurfaceState::default();
        assert!(surface.click_through);

        surface.apply(&OverlayCommand::ShowApprovalCard {
            id: 1,
            verb: "shell".to_owned(),
            target_app: "terminal".to_owned(),
            detail: "ls".to_owned(),
            reason: "requires approval".to_owned(),
            countdown_secs: 10,
        });
        assert!(!surface.click_through);
        assert!(surface.approval_visible);

        surface.apply(&OverlayCommand::HideApprovalCard { id: 1 });
        assert!(surface.click_through);
        assert!(!surface.approval_visible);
    }
}
