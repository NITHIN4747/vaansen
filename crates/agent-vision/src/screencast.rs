use std::os::fd::OwnedFd;

use ashpd::desktop::PersistMode;
use ashpd::desktop::screencast::{
    CursorMode, Screencast, SelectSourcesOptions, SourceType, Stream,
};
use tracing::debug;

use crate::error::VisionError;
use crate::restore_token::RestoreTokenStore;

#[derive(Debug)]
pub struct ScreenCastSessionHandle {
    pub pipewire_fd: OwnedFd,
    pub node_id: u32,
    pub size: Option<(i32, i32)>,
    pub position: Option<(i32, i32)>,
    pub restore_token: Option<String>,
}

pub async fn open_screencast_session(
    token_store: &RestoreTokenStore,
) -> Result<ScreenCastSessionHandle, VisionError> {
    let saved_token = token_store.load()?;
    let proxy = Screencast::new().await?;
    let session = proxy.create_session(Default::default()).await?;

    let mut options = SelectSourcesOptions::default()
        .set_cursor_mode(CursorMode::METADATA)
        .set_sources(SourceType::MONITOR)
        .set_multiple(false)
        .set_persist_mode(PersistMode::ExplicitlyRevoked);

    if let Some(ref token) = saved_token {
        options = options.set_restore_token(Some(token.as_str()));
    }

    proxy.select_sources(&session, options).await?;
    let response = proxy
        .start(&session, None, Default::default())
        .await?
        .response()?;

    let new_token = response.restore_token().map(str::to_owned);
    if let Some(ref token) = new_token {
        token_store.save(token)?;
        debug!("persisted ScreenCast restore_token (mode 0600)");
    }

    let first_stream: &Stream = response
        .streams()
        .first()
        .ok_or(VisionError::NoStreamReturned)?;
    let pipewire_fd = proxy
        .open_pipe_wire_remote(&session, Default::default())
        .await?;

    Ok(ScreenCastSessionHandle {
        pipewire_fd,
        node_id: first_stream.pipe_wire_node_id(),
        size: first_stream.size(),
        position: first_stream.position(),
        restore_token: new_token,
    })
}
