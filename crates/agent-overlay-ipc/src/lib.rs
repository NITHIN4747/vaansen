pub mod protocol;
pub mod transport;

pub use protocol::{AnnotationKind, ApprovalDecision, ApprovalResponse, OverlayCommand};
pub use transport::{
    GnomeOverlayClient, OverlayIpcError, bind_overlay_socket, default_overlay_socket_path,
};
