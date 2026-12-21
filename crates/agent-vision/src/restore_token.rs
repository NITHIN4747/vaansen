use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::error::VisionError;

#[derive(Clone, Debug)]
pub struct RestoreTokenStore {
    path: PathBuf,
}

impl RestoreTokenStore {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    #[must_use]
    pub fn default_xdg() -> Self {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            path: base.join("vaansen").join("screencast_token"),
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Option<String>, VisionError> {
        match std::fs::read_to_string(&self.path) {
            Ok(raw) => {
                let trimmed = raw.trim().to_owned();
                if trimmed.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(trimmed))
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(VisionError::Io(err)),
        }
    }

    pub fn save(&self, token: &str) -> Result<(), VisionError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&self.path, token.trim())?;
        let perms = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(&self.path, perms)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_with_0600_permissions_and_roundtrips() {
        let dir = std::env::temp_dir().join(format!("vaansen_token_{}", std::process::id()));
        let store = RestoreTokenStore::new(dir.join("screencast_token"));
        assert_eq!(store.load().expect("load missing"), None);

        store.save("restore-abc-123").expect("save token");
        assert_eq!(
            store.load().expect("load saved").as_deref(),
            Some("restore-abc-123")
        );

        let mode = std::fs::metadata(store.path())
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
