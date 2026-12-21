use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use thiserror::Error;
use tokio::net::UnixListener;
use zbus::Connection;

use crate::protocol::OverlayCommand;

const BRIDGE_BUS_NAME: &str = "org.vaansen.Bridge";
const BRIDGE_OBJ_PATH: &str = "/org/vaansen/Bridge";
const BRIDGE_IFACE: &str = "org.vaansen.Bridge";

#[derive(Debug, Error)]
pub enum OverlayIpcError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("D-Bus error: {0}")]
    Dbus(#[from] zbus::Error),
}

#[must_use]
pub fn default_overlay_socket_path() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("vaansen").join("overlay.sock")
}

pub fn bind_overlay_socket(path: &PathBuf) -> Result<UnixListener, OverlayIpcError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub struct GnomeOverlayClient {
    conn: Connection,
}

impl GnomeOverlayClient {
    pub async fn connect_session() -> Result<Self, OverlayIpcError> {
        let conn = Connection::session().await?;
        Ok(Self { conn })
    }

    pub async fn send(&self, command: &OverlayCommand) -> Result<(), OverlayIpcError> {
        let payload = serde_json::to_string(command)?;
        self.conn
            .call_method(
                Some(BRIDGE_BUS_NAME),
                BRIDGE_OBJ_PATH,
                Some(BRIDGE_IFACE),
                "UpdateOverlay",
                &(payload,),
            )
            .await?;
        Ok(())
    }
}
