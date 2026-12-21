use agent_types::{LogicalPoint, ModifierKey, MouseButton};
use agent_vision::{MonitorGeometry, RestoreTokenStore, frame_to_logical};
use ashpd::desktop::remote_desktop::{
    Axis, DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions,
};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, Session};
use tracing::debug;

use crate::error::InputError;
use crate::keysym::{char_to_x11_keysym, modifier_to_x11_keysym, named_key_to_x11_keysym};

const BTN_LEFT: i32 = 0x110;
const BTN_RIGHT: i32 = 0x111;
const BTN_MIDDLE: i32 = 0x112;

/// Safe initial coordinate to avoid GNOME 50's `(0, 0)` Activities hot-corner quirk.
const SAFE_INIT_X: f64 = 120.0;
const SAFE_INIT_Y: f64 = 120.0;

pub struct PortalRemoteDesktop {
    proxy: RemoteDesktop,
    session: Session<RemoteDesktop>,
    stream_node_id: u32,
}

impl PortalRemoteDesktop {
    pub async fn connect(token_store: &RestoreTokenStore) -> Result<Self, InputError> {
        let saved_token = token_store.load()?;
        let remote_desktop = RemoteDesktop::new().await?;
        let screencast = Screencast::new().await?;
        let session = remote_desktop.create_session(Default::default()).await?;

        let mut dev_opts = SelectDevicesOptions::default()
            .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
            .set_persist_mode(PersistMode::ExplicitlyRevoked);
        if let Some(ref token) = saved_token {
            dev_opts = dev_opts.set_restore_token(Some(token.as_str()));
        }
        remote_desktop.select_devices(&session, dev_opts).await?;

        screencast
            .select_sources(
                &session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(CursorMode::METADATA)
                    .set_sources(SourceType::MONITOR)
                    .set_multiple(false)
                    .set_persist_mode(PersistMode::ExplicitlyRevoked),
            )
            .await?;

        let response = remote_desktop
            .start(&session, None, Default::default())
            .await?
            .response()?;

        if let Some(token) = response.restore_token() {
            token_store.save(token)?;
            debug!("persisted RemoteDesktop restore_token (mode 0600)");
        }

        let stream_node_id = response
            .streams()
            .first()
            .ok_or(InputError::MissingStream)?
            .pipe_wire_node_id();

        // Nudge pointer away from (0, 0) so GNOME's Activities hot corner does not trigger.
        remote_desktop
            .notify_pointer_motion_absolute(
                &session,
                stream_node_id,
                SAFE_INIT_X,
                SAFE_INIT_Y,
                Default::default(),
            )
            .await?;

        Ok(Self {
            proxy: remote_desktop,
            session,
            stream_node_id,
        })
    }

    pub async fn move_and_click_frame_coords(
        &self,
        frame_x: u32,
        frame_y: u32,
        monitor: &MonitorGeometry,
        button: MouseButton,
    ) -> Result<LogicalPoint, InputError> {
        let logical = frame_to_logical(frame_x, frame_y, monitor);
        self.move_and_click(logical, button).await?;
        Ok(logical)
    }

    pub async fn move_and_click(
        &self,
        target: LogicalPoint,
        button: MouseButton,
    ) -> Result<(), InputError> {
        self.proxy
            .notify_pointer_motion_absolute(
                &self.session,
                self.stream_node_id,
                f64::from(target.x),
                f64::from(target.y),
                Default::default(),
            )
            .await?;

        let evdev_btn = match button {
            MouseButton::Left => BTN_LEFT,
            MouseButton::Right => BTN_RIGHT,
            MouseButton::Middle => BTN_MIDDLE,
        };
        self.proxy
            .notify_pointer_button(
                &self.session,
                evdev_btn,
                KeyState::Pressed,
                Default::default(),
            )
            .await?;
        self.proxy
            .notify_pointer_button(
                &self.session,
                evdev_btn,
                KeyState::Released,
                Default::default(),
            )
            .await?;
        Ok(())
    }

    pub async fn scroll(&self, delta_x: i32, delta_y: i32) -> Result<(), InputError> {
        if delta_y != 0 {
            self.proxy
                .notify_pointer_axis_discrete(
                    &self.session,
                    Axis::Vertical,
                    delta_y,
                    Default::default(),
                )
                .await?;
        }
        if delta_x != 0 {
            self.proxy
                .notify_pointer_axis_discrete(
                    &self.session,
                    Axis::Horizontal,
                    delta_x,
                    Default::default(),
                )
                .await?;
        }
        Ok(())
    }

    pub async fn type_text(&self, text: &str) -> Result<(), InputError> {
        for ch in text.chars() {
            let keysym =
                char_to_x11_keysym(ch).ok_or_else(|| InputError::UnsupportedKey(ch.to_string()))?;
            self.proxy
                .notify_keyboard_keysym(
                    &self.session,
                    keysym,
                    KeyState::Pressed,
                    Default::default(),
                )
                .await?;
            self.proxy
                .notify_keyboard_keysym(
                    &self.session,
                    keysym,
                    KeyState::Released,
                    Default::default(),
                )
                .await?;
        }
        Ok(())
    }

    pub async fn key_chord(&self, modifiers: &[ModifierKey], key: &str) -> Result<(), InputError> {
        let key_sym = named_key_to_x11_keysym(key)
            .ok_or_else(|| InputError::UnsupportedKey(key.to_owned()))?;

        for &m in modifiers {
            self.proxy
                .notify_keyboard_keysym(
                    &self.session,
                    modifier_to_x11_keysym(m),
                    KeyState::Pressed,
                    Default::default(),
                )
                .await?;
        }

        let main_result = self
            .proxy
            .notify_keyboard_keysym(
                &self.session,
                key_sym,
                KeyState::Pressed,
                Default::default(),
            )
            .await;
        let _ = self
            .proxy
            .notify_keyboard_keysym(
                &self.session,
                key_sym,
                KeyState::Released,
                Default::default(),
            )
            .await;

        // Always release modifiers in reverse order even if main key fails.
        for &m in modifiers.iter().rev() {
            let _ = self
                .proxy
                .notify_keyboard_keysym(
                    &self.session,
                    modifier_to_x11_keysym(m),
                    KeyState::Released,
                    Default::default(),
                )
                .await;
        }

        main_result?;
        Ok(())
    }

    pub async fn release_all_modifiers(&self) {
        for m in [
            ModifierKey::Ctrl,
            ModifierKey::Shift,
            ModifierKey::Alt,
            ModifierKey::Super,
        ] {
            let _ = self
                .proxy
                .notify_keyboard_keysym(
                    &self.session,
                    modifier_to_x11_keysym(m),
                    KeyState::Released,
                    Default::default(),
                )
                .await;
        }
    }
}
