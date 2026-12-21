use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_audio::{
    AudioInputConfig, FRAME_SAMPLES_16K, PipeWireCapture, VadConfig, VadEvent, VadWorker,
};
use agent_core::journal::{AuditJournal, AuditRecord};
use agent_core::residency_mgr::ResidencyManager;
use agent_core::state::CoreState;
use agent_input::PortalRemoteDesktop;
use agent_overlay_ipc::{AnnotationKind, GnomeOverlayClient, OverlayCommand};
use agent_providers::{
    ChatMessage, LlamaServerClient, LlmProvider, LlmRequest, LlmStreamChunk, SidecarWyomingStt,
    SttProvider,
};
use agent_router::{
    FastPathAction, match_fast_path, normalize_app_id, validate_llm_action_json, wrap_untrusted_ocr,
};
use agent_safety::SafetyPolicy;
use agent_types::{
    ActionIntent, CompanionState, LatencyMetrics, LogicalPoint, LogicalRect, SafetyVerdict,
    WindowContext,
};
use agent_vision::{BridgeClient, RestoreTokenStore};
use anyhow::Context;
use ringbuf::HeapRb;
use ringbuf::traits::Split;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};
use tracing_subscriber::EnvFilter;

async fn execute_validated_intent(
    intent: &ActionIntent,
    verdict: &SafetyVerdict,
    overlay: Option<&GnomeOverlayClient>,
    portal: &mut Option<PortalRemoteDesktop>,
    token_store: &RestoreTokenStore,
) {
    match verdict {
        SafetyVerdict::Allow => match intent {
            ActionIntent::OpenApp { app_id } => {
                let resolved = normalize_app_id(app_id);
                let _ = tokio::process::Command::new("gtk-launch")
                    .arg(&resolved)
                    .spawn();
            }
            ActionIntent::Click { target, button, .. } => {
                if let Some(ov) = overlay {
                    let _ = ov
                        .send(&OverlayCommand::ShowAnnotation {
                            annotation: AnnotationKind::FlyingReticle {
                                from: LogicalPoint { x: 120, y: 120 },
                                to: *target,
                                duration_ms: 150,
                            },
                        })
                        .await;
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
                if portal.is_none() {
                    *portal = PortalRemoteDesktop::connect(token_store).await.ok();
                }
                if let Some(rd) = portal.as_ref()
                    && let Err(err) = rd.move_and_click(*target, *button).await
                {
                    warn!(?err, "RemoteDesktop click failed");
                }
            }
            ActionIntent::TypeText { text, .. } => {
                if portal.is_none() {
                    *portal = PortalRemoteDesktop::connect(token_store).await.ok();
                }
                if let Some(rd) = portal.as_ref()
                    && let Err(err) = rd.type_text(text).await
                {
                    warn!(?err, "RemoteDesktop type_text failed");
                }
            }
            ActionIntent::KeyChord { modifiers, key } => {
                if portal.is_none() {
                    *portal = PortalRemoteDesktop::connect(token_store).await.ok();
                }
                if let Some(rd) = portal.as_ref()
                    && let Err(err) = rd.key_chord(modifiers, key).await
                {
                    warn!(?err, "RemoteDesktop key_chord failed");
                }
            }
            ActionIntent::Scroll { delta_x, delta_y } => {
                if portal.is_none() {
                    *portal = PortalRemoteDesktop::connect(token_store).await.ok();
                }
                if let Some(rd) = portal.as_ref()
                    && let Err(err) = rd.scroll(*delta_x, *delta_y).await
                {
                    warn!(?err, "RemoteDesktop scroll failed");
                }
            }
            _ => {}
        },
        SafetyVerdict::GuideOnly => {
            if let ActionIntent::Click { target, .. } = intent
                && let Some(ov) = overlay
            {
                let _ = ov
                    .send(&OverlayCommand::ShowAnnotation {
                        annotation: AnnotationKind::SpotlightRing {
                            target: LogicalRect {
                                x: target.x.saturating_sub(24),
                                y: target.y.saturating_sub(24),
                                width: 48,
                                height: 48,
                            },
                            label: Some("Guide target".to_owned()),
                        },
                    })
                    .await;
            }
        }
        SafetyVerdict::RequireApproval { reason } => {
            if let Some(ov) = overlay {
                let _ = ov
                    .send(&OverlayCommand::ShowApprovalCard {
                        id: now_ms(),
                        verb: "action".to_owned(),
                        target_app: "desktop".to_owned(),
                        detail: format!("{intent:?}"),
                        reason: reason.clone(),
                        countdown_secs: 10,
                    })
                    .await;
            }
        }
        SafetyVerdict::Deny { reason } => {
            warn!(%reason, "action denied by safety policy");
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

async fn push_pill(
    overlay: Option<&GnomeOverlayClient>,
    state: &CoreState,
    caption_user: Option<String>,
    caption_agent: Option<String>,
) {
    if let Some(ov) = overlay {
        let _ = ov
            .send(&OverlayCommand::SetCompanionState {
                state: state.companion,
                mode: state.mode,
                vad_energy: 0.0,
                caption_user,
                caption_agent,
                elapsed_ms: None,
            })
            .await;
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,ort=warn")),
        )
        .init();

    let blocklist_toml = include_str!("../../../config/blocklist.toml");
    let policy = SafetyPolicy::from_toml(blocklist_toml).context("load blocklist policy")?;

    let data_dir = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("vaansen");
    std::fs::create_dir_all(&data_dir).context("create vaansen data directory")?;
    let journal = AuditJournal::open_in_dir(&data_dir).context("open SQLite WAL journal")?;
    let residency = ResidencyManager::new(8192, 2048);

    let mut state = CoreState::new(350, 12);
    let agent_speaking = Arc::new(AtomicBool::new(false));
    let mut portal_input: Option<PortalRemoteDesktop> = None;
    let token_store = RestoreTokenStore::default_xdg();
    let mut current_window = WindowContext::default();
    let default_bounds = [LogicalRect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1200,
    }];

    // Local providers (loopback only, zero cloud calls)
    let stt = SidecarWyomingStt::new("http://127.0.0.1:10300", Duration::from_secs(10))
        .context("init local STT client")?;
    let llm = LlamaServerClient::new("http://127.0.0.1:8080", Duration::from_secs(30))
        .context("init local llama-server client")?;

    // Audio capture -> lock-free SPSC ring buffer -> Silero VAD worker
    let rb = HeapRb::<f32>::new(FRAME_SAMPLES_16K * 32);
    let (prod, cons) = rb.split();
    let (vad_tx, mut vad_rx) = mpsc::channel::<VadEvent>(64);
    let _capture = PipeWireCapture::spawn(AudioInputConfig::default(), prod)
        .context("start PipeWire capture")?;
    let _vad_worker = VadWorker::spawn(
        VadConfig::default(),
        cons,
        vad_tx,
        Arc::clone(&agent_speaking),
        state.cancellation_token(),
    )
    .context("start Silero VAD worker")?;

    // GNOME Shell D-Bus bridge + overlay client (hidden when idle)
    let bridge = BridgeClient::connect_session().await.ok();
    let overlay = GnomeOverlayClient::connect_session().await.ok();
    push_pill(overlay.as_ref(), &state, None, None).await;

    let snap = residency.snapshot();
    info!(
        mode = ?state.mode,
        companion = ?state.companion,
        local_only = state.local_only,
        mem_available_mb = ?snap.mem_available_mb,
        platform_profile = ?snap.platform_profile,
        bridge_connected = bridge.is_some(),
        "vaansen agent-core live loop started"
    );

    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .context("register SIGTERM handler")?;
    let mut focus_tick = tokio::time::interval(Duration::from_millis(250));

    loop {
        tokio::select! {
            res = tokio::signal::ctrl_c() => {
                res.context("listen for SIGINT")?;
                break;
            }
            _ = sigterm.recv() => {
                break;
            }
            _ = focus_tick.tick() => {
                if let Some(ref br) = bridge {
                    match br.get_focused_window(now_ms()).await {
                        Ok(win) => {
                            let sensitive = policy.is_window_sensitive(&win).is_some();
                            current_window = win;
                            let next_state = if sensitive {
                                CompanionState::PausedPrivacy
                            } else if state.companion == CompanionState::PausedPrivacy {
                                CompanionState::Idle
                            } else {
                                state.companion
                            };
                            if next_state != state.companion {
                                state.companion = next_state;
                                push_pill(overlay.as_ref(), &state, None, None).await;
                            }
                        }
                        Err(err) => {
                            if state.companion != CompanionState::PausedPrivacy {
                                warn!(?err, "gnome-bridge D-Bus call failed; failing closed");
                            }
                            state.on_bridge_disconnect();
                            push_pill(overlay.as_ref(), &state, None, None).await;
                        }
                    }
                }
            }
            Some(ev) = vad_rx.recv() => {
                if state.companion == CompanionState::PausedPrivacy {
                    continue;
                }
                match ev {
                    VadEvent::Start { .. } => {
                        state.companion = CompanionState::Listening;
                        push_pill(overlay.as_ref(), &state, None, None).await;
                    }
                    VadEvent::End { samples } => {
                        state.companion = CompanionState::Thinking;
                        push_pill(overlay.as_ref(), &state, None, None).await;

                        match stt.transcribe_16k(&samples).await {
                            Ok(transcript) if !transcript.trim().is_empty() => {
                                info!(%transcript, "stt transcript");
                                if let Some(action) = match_fast_path(&transcript) {
                                    match action {
                                        FastPathAction::Abort => state.trigger_abort(),
                                        FastPathAction::Pause => {
                                            state.companion = CompanionState::PausedPrivacy;
                                        }
                                        FastPathAction::ToggleLocalOnly => {
                                            state.local_only = !state.local_only;
                                        }
                                        FastPathAction::SetMode(m) => {
                                            state.mode = m;
                                        }
                                        FastPathAction::Intent(intent) => {
                                            let verdict = policy.evaluate(
                                                state.mode,
                                                &current_window,
                                                &default_bounds,
                                                &intent,
                                            );
                                            execute_validated_intent(
                                                &intent,
                                                &verdict,
                                                overlay.as_ref(),
                                                &mut portal_input,
                                                &token_store,
                                            )
                                            .await;
                                            let _ = journal
                                                .record(AuditRecord {
                                                    timestamp_ms: i64::try_from(now_ms()).unwrap_or(0),
                                                    wm_class: current_window.wm_class.clone(),
                                                    action_kind: "fast_path".to_owned(),
                                                    verdict: format!("{verdict:?}"),
                                                    metrics: LatencyMetrics::default(),
                                                })
                                                .await;
                                        }
                                        FastPathAction::VolumeDelta(_) | FastPathAction::ToggleMute => {}
                                    }
                                    push_pill(overlay.as_ref(), &state, Some(transcript), None).await;
                                } else {
                                    let (tx, mut rx) = mpsc::channel(32);
                                    let req = LlmRequest {
                                        model: "qwen3.5:2b".to_owned(),
                                        messages: vec![
                                            ChatMessage {
                                                role: "system".to_owned(),
                                                content: format!(
                                                    "You are Vaansen on Ubuntu GNOME Wayland (active window: {} - {}). Reply in 1 short sentence, OR emit a single JSON ActionIntent using exact app_ids (google-chrome, org.gnome.Nautilus, org.gnome.Ptyxis).\n{}",
                                                    current_window.wm_class,
                                                    current_window.title,
                                                    wrap_untrusted_ocr("")
                                                ),
                                            },
                                            ChatMessage {
                                                role: "user".to_owned(),
                                                content: transcript.clone(),
                                            },
                                        ],
                                        temperature: 0.7,
                                        max_tokens: 80,
                                        json_schema: None,
                                    };
                                    if llm.chat_stream(req, tx).await.is_ok() {
                                        let mut reply = String::new();
                                        while let Some(chunk) = rx.recv().await {
                                            match chunk {
                                                LlmStreamChunk::Delta(d) => reply.push_str(&d),
                                                LlmStreamChunk::Done => break,
                                            }
                                        }
                                        info!(%reply, "vaansen reply");
                                        if let Ok((intent, verdict)) = validate_llm_action_json(
                                            reply.trim(),
                                            &policy,
                                            state.mode,
                                            &current_window,
                                            &default_bounds,
                                        ) {
                                            info!(?intent, ?verdict, "validated LLM action");
                                            execute_validated_intent(
                                                &intent,
                                                &verdict,
                                                overlay.as_ref(),
                                                &mut portal_input,
                                                &token_store,
                                            )
                                            .await;
                                        } else {
                                            debug!("non-JSON reply");
                                        }
                                        push_pill(
                                            overlay.as_ref(),
                                            &state,
                                            Some(transcript),
                                            Some(reply),
                                        )
                                        .await;
                                    } else {
                                        debug!("llama-server not running on 127.0.0.1:8080");
                                    }
                                }
                            }
                            Ok(_) => {}
                            Err(err) => {
                                debug!(?err, samples = samples.len(), "STT sidecar unavailable on 127.0.0.1:10300");
                            }
                        }

                        state.companion = CompanionState::Idle;
                        push_pill(overlay.as_ref(), &state, None, None).await;
                    }
                    VadEvent::Energy(_) => {}
                }
            }
        }
    }

    state.trigger_abort();
    state.companion = CompanionState::Idle;
    push_pill(overlay.as_ref(), &state, None, None).await;
    info!("vaansen shutdown complete");
    Ok(())
}
