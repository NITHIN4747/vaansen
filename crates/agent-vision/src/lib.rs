pub mod atspi_tree;
pub mod bridge_client;
pub mod coord_transform;
pub mod error;
pub mod restore_token;
pub mod screencast;
pub mod tile_diff;
pub mod video_capture;

pub use atspi_tree::{
    AtspiElement, is_actionable_role, is_protected_role, query_a11y_bus_address,
    query_focused_atspi_elements,
};
pub use bridge_client::BridgeClient;
pub use coord_transform::{
    BufferPx, MonitorGeometry, MonitorLogical, PortalRemoteDesktopPoint, buffer_to_monitor_logical,
    frame_to_logical, to_portal_point,
};
pub use error::VisionError;
pub use restore_token::RestoreTokenStore;
pub use screencast::{ScreenCastSessionHandle, open_screencast_session};
pub use tile_diff::{DirtyRegion, FrameDiff, TILE_SIZE, TileDiffer};
pub use video_capture::{
    CroppedFrame, LatestFrame, LatestFrameBuffer, PipeWireVideoCapture, crop_dirty_region,
    encode_downscaled_bmp_base64, encode_downscaled_som_bmp_base64, mask_overlay_regions,
};
