use agent_types::WindowContext;
use zbus::Connection;

use crate::error::VisionError;

const BRIDGE_BUS_NAME: &str = "org.vaansen.Bridge";
const BRIDGE_OBJ_PATH: &str = "/org/vaansen/Bridge";
const BRIDGE_IFACE: &str = "org.vaansen.Bridge";

pub struct BridgeClient {
    conn: Connection,
}

impl BridgeClient {
    pub async fn connect_session() -> Result<Self, VisionError> {
        let conn = Connection::session().await?;
        Ok(Self { conn })
    }

    pub async fn get_focused_window(
        &self,
        timestamp_ms: u64,
    ) -> Result<WindowContext, VisionError> {
        let reply = self
            .conn
            .call_method(
                Some(BRIDGE_BUS_NAME),
                BRIDGE_OBJ_PATH,
                Some(BRIDGE_IFACE),
                "GetFocusedWindow",
                &(),
            )
            .await?;

        let (wm_class, title, is_locked, is_fullscreen): (String, String, bool, bool) =
            reply.body().deserialize()?;

        Ok(WindowContext {
            window_id: None,
            wm_class,
            title,
            is_locked,
            is_fullscreen,
            frame_hash: None,
            timestamp_ms,
        })
    }
}
