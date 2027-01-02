use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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
    ChatMessage, CroppedOcrRequest, LlamaServerClient, LlmProvider, LlmRequest, LlmStreamChunk,
    LoopbackOcrClient, OcrLine, OcrProvider, SidecarWyomingStt, SttProvider,
};
use agent_router::{
    FastPathAction, build_ui_elements, format_ui_elements_context, is_actionable_utterance,
    is_click_request, is_filler_fragment, llm_action_json_schema, match_fast_path,
    normalize_app_id, resolve_semantic_element_click, validate_llm_action_with_elements,
};
use agent_safety::SafetyPolicy;
use agent_types::{
    ActionIntent, CompanionState, LatencyMetrics, LogicalRect, MouseButton, SafetyVerdict,
    WindowContext,
};
use agent_vision::{
    BridgeClient, LatestFrameBuffer, MonitorGeometry, PipeWireVideoCapture, RestoreTokenStore,
    crop_dirty_region, encode_downscaled_som_bmp_base64, query_focused_atspi_elements,
};
use anyhow::Context;
use ringbuf::HeapRb;
use ringbuf::traits::Split;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};
use tracing_subscriber::EnvFilter;

struct DispatchContext<'a> {
    overlay: Option<&'a GnomeOverlayClient>,
    portal: &'a mut Option<PortalRemoteDesktop>,
    token_store: &'a RestoreTokenStore,
    bridge: Option<&'a BridgeClient>,
    expected_wm_class: &'a str,
    latest_frame: &'a LatestFrameBuffer,
}

async fn execute_validated_intent(
    intent: &ActionIntent,
    verdict: &SafetyVerdict,
    ctx: &mut DispatchContext<'_>,
) {
    let overlay = ctx.overlay;
    let portal = &mut *ctx.portal;
    let token_store = ctx.token_store;
    let bridge = ctx.bridge;
    let expected_wm_class = ctx.expected_wm_class;
    let latest_frame = ctx.latest_frame;
    match verdict {
        SafetyVerdict::Allow => match intent {
            ActionIntent::OpenApp { app_id } => {
                let resolved = normalize_app_id(app_id);
                if matches!(resolved.as_str(), "microsoft-edge" | "google-chrome") {
                    let _ = tokio::process::Command::new(&resolved)
                        .arg("--force-renderer-accessibility")
                        .spawn();
                } else {
                    let _ = tokio::process::Command::new("gtk-launch")
                        .arg(&resolved)
                        .spawn();
                }
            }
            ActionIntent::Click {
                target,
                button,
                expected_frame_hash,
                ..
            } => {
                if portal.is_none() {
                    match PortalRemoteDesktop::connect(token_store).await {
                        Ok(rd) => *portal = Some(rd),
                        Err(err) => {
                            warn!(?err, "RemoteDesktop portal connect failed");
                            return;
                        }
                    }
                }
                // Separate hover from click so tooltips/hover states settle before button press.
                if let Some(rd) = portal.as_ref()
                    && let Err(err) = rd.hover(*target).await
                {
                    warn!(?err, "RemoteDesktop hover failed");
                    return;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;

                // Pre-dispatch focus & frame staleness re-check right before firing button down/up.
                if let Some(br) = bridge
                    && let Ok(fresh_win) = br.get_focused_window(now_ms()).await
                    && (fresh_win.is_locked || fresh_win.wm_class != expected_wm_class)
                {
                    warn!(
                        expected = %expected_wm_class,
                        actual = %fresh_win.wm_class,
                        locked = fresh_win.is_locked,
                        "pre-dispatch focus check aborted click"
                    );
                    return;
                }
                if let Some(expected_hash) = expected_frame_hash
                    && let Some(fresh_frame) = latest_frame.snapshot()
                    && fresh_frame.diff.frame_hash != *expected_hash
                {
                    warn!("pre-dispatch frame_hash drifted during hover; aborting click");
                    return;
                }

                if let Some(rd) = portal.as_ref()
                    && let Err(err) = rd.click_current(*button).await
                {
                    warn!(?err, "RemoteDesktop click failed");
                }
            }
            ActionIntent::TypeText { text, .. } => {
                if portal.is_none() {
                    match PortalRemoteDesktop::connect(token_store).await {
                        Ok(rd) => *portal = Some(rd),
                        Err(err) => {
                            warn!(?err, "RemoteDesktop portal connect failed");
                            return;
                        }
                    }
                }
                if let Some(rd) = portal.as_ref()
                    && let Err(err) = rd.type_text(text).await
                {
                    warn!(?err, "RemoteDesktop type_text failed");
                }
            }
            ActionIntent::KeyChord { modifiers, key } => {
                if portal.is_none() {
                    match PortalRemoteDesktop::connect(token_store).await {
                        Ok(rd) => *portal = Some(rd),
                        Err(err) => {
                            warn!(?err, "RemoteDesktop portal connect failed");
                            return;
                        }
                    }
                }
                if let Some(rd) = portal.as_ref()
                    && let Err(err) = rd.key_chord(modifiers, key).await
                {
                    warn!(?err, "RemoteDesktop key_chord failed");
                }
            }
            ActionIntent::Scroll { delta_x, delta_y } => {
                if portal.is_none() {
                    match PortalRemoteDesktop::connect(token_store).await {
                        Ok(rd) => *portal = Some(rd),
                        Err(err) => {
                            warn!(?err, "RemoteDesktop portal connect failed");
                            return;
                        }
                    }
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

struct RuntimeCtx {
    state: CoreState,
    portal_input: Option<PortalRemoteDesktop>,
    current_window: WindowContext,
    monitor_geom: MonitorGeometry,
    ocr_cache: Vec<OcrLine>,
    last_ocr_frame_hash: Option<u64>,
}

struct TurnServices {
    policy: SafetyPolicy,
    journal: AuditJournal,
    stt: SidecarWyomingStt,
    llm: LlamaServerClient,
    ocr: LoopbackOcrClient,
    use_ocr: bool,
    bridge: Option<BridgeClient>,
    overlay: Option<GnomeOverlayClient>,
    latest_frame: LatestFrameBuffer,
    rd_token_store: RestoreTokenStore,
    default_bounds: [LogicalRect; 1],
    agent_speaking: Arc<AtomicBool>,
}

fn needs_visual_context(transcript: &str, ui_elements_empty: bool) -> bool {
    if ui_elements_empty {
        return true;
    }
    let lower = transcript.to_ascii_lowercase();
    [
        "see",
        "screen",
        "look",
        "color",
        "thumbnail",
        "icon",
        "picture",
        "image",
        "watch",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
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

    let state = CoreState::new(350, 12);
    let agent_speaking = Arc::new(AtomicBool::new(false));
    let mut portal_input: Option<PortalRemoteDesktop> = None;
    let screencast_token_store = RestoreTokenStore::default_xdg();
    let rd_token_store = RestoreTokenStore::new(
        screencast_token_store
            .path()
            .with_file_name("remote_desktop_token"),
    );
    let current_window = WindowContext::default();
    let ocr_cache: Vec<OcrLine> = Vec::new();
    let last_ocr_frame_hash: Option<u64> = None;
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
    let use_ocr = std::env::var_os("VAANSEN_USE_OCR").is_some();
    let ocr = LoopbackOcrClient::new("http://127.0.0.1:8090", Duration::from_secs(5))
        .context("init local OCR client")?;

    // Latest-frame screen buffer + optional PipeWire ScreenCast capture (no H.264/WebRTC)
    let latest_frame = LatestFrameBuffer::new();
    let overlay_masks = Arc::new(Mutex::new(vec![LogicalRect {
        x: 760,
        y: 36,
        width: 400,
        height: 48,
    }]));
    let mut monitor_geom = MonitorGeometry {
        logical_x: 0,
        logical_y: 0,
        logical_width: 1920,
        logical_height: 1200,
        physical_width: 1920,
        physical_height: 1200,
        scale_factor: 1.0,
    };
    let _video_capture = if std::env::var_os("VAANSEN_SCREENCAST").is_some() {
        match PortalRemoteDesktop::connect_with_screencast().await {
            Ok((rd, stream)) => {
                portal_input = Some(rd);
                if let Some((w, h)) = stream.size {
                    monitor_geom.logical_width = u32::try_from(w.max(1)).unwrap_or(1920);
                    monitor_geom.logical_height = u32::try_from(h.max(1)).unwrap_or(1200);
                }
                if let Some((x, y)) = stream.position {
                    monitor_geom.logical_x = x;
                    monitor_geom.logical_y = y;
                }
                match PipeWireVideoCapture::spawn(
                    stream.pipewire_fd,
                    stream.node_id,
                    latest_frame.clone(),
                    Arc::clone(&overlay_masks),
                    false,
                ) {
                    Ok(cap) => Some(cap),
                    Err(err) => {
                        warn!(?err, "PipeWireVideoCapture spawn failed");
                        None
                    }
                }
            }
            Err(err) => {
                warn!(
                    ?err,
                    "combined RemoteDesktop+ScreenCast portal failed; continuing without video stream"
                );
                None
            }
        }
    } else {
        None
    };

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

    let ctx = Arc::new(tokio::sync::Mutex::new(RuntimeCtx {
        state,
        portal_input,
        current_window,
        monitor_geom,
        ocr_cache,
        last_ocr_frame_hash,
    }));
    let services = Arc::new(TurnServices {
        policy,
        journal,
        stt,
        llm,
        ocr,
        use_ocr,
        bridge,
        overlay,
        latest_frame,
        rd_token_store,
        default_bounds,
        agent_speaking,
    });

    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .context("register SIGTERM handler")?;
    let mut focus_tick = tokio::time::interval(Duration::from_millis(250));

    let ctl_sock_path = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("vaansen.sock");
    let _ = std::fs::remove_file(&ctl_sock_path);
    let ctl_listener = tokio::net::UnixListener::bind(&ctl_sock_path).ok();
    if ctl_listener.is_some() {
        info!(path = %ctl_sock_path.display(), "control socket listening");
    }

    loop {
        tokio::select! {
            res = tokio::signal::ctrl_c() => {
                res.context("listen for SIGINT")?;
                break;
            }
            _ = sigterm.recv() => {
                break;
            }
            Ok((mut stream, _)) = async {
                match ctl_listener.as_ref() {
                    Some(l) => l.accept().await,
                    None => std::future::pending().await,
                }
            } => {
                use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
                let mut line = String::new();
                if BufReader::new(&mut stream).read_line(&mut line).await.is_ok() {
                    let cmd = line.trim().to_ascii_lowercase();
                    let mut guard = ctx.lock().await;
                    let resp = match cmd.as_str() {
                        "drive" => {
                            guard.state.mode = agent_types::AgentMode::Drive;
                            "mode=Drive".to_owned()
                        }
                        "guide" => {
                            guard.state.mode = agent_types::AgentMode::Guide;
                            "mode=Guide".to_owned()
                        }
                        "toggle" => {
                            guard.state.mode = match guard.state.mode {
                                agent_types::AgentMode::Drive => agent_types::AgentMode::Guide,
                                _ => agent_types::AgentMode::Drive,
                            };
                            format!("mode={:?}", guard.state.mode)
                        }
                        "abort" => {
                            guard.state.trigger_abort();
                            "aborted".to_owned()
                        }
                        "pause" => {
                            guard.state.companion = CompanionState::PausedPrivacy;
                            "companion=PausedPrivacy".to_owned()
                        }
                        "status" => {
                            format!(
                                "mode={:?} companion={:?} local_only={}",
                                guard.state.mode, guard.state.companion, guard.state.local_only
                            )
                        }
                        _ => "unknown".to_owned(),
                    };
                    push_pill(services.overlay.as_ref(), &guard.state, None, None).await;
                    let _ = stream.write_all(format!("{resp}\n").as_bytes()).await;
                }
            }
            _ = focus_tick.tick() => {
                if let Some(ref br) = services.bridge {
                    match br.get_focused_window(now_ms()).await {
                        Ok(win) => {
                            let sensitive = services.policy.is_window_sensitive(&win).is_some();
                            let mut guard = ctx.lock().await;
                            let changed = win.wm_class != guard.current_window.wm_class;
                            if changed {
                                guard.ocr_cache.clear();
                                guard.last_ocr_frame_hash = None;
                            }
                            guard.current_window = win;
                            let next_state = if sensitive {
                                CompanionState::PausedPrivacy
                            } else if guard.state.companion == CompanionState::PausedPrivacy {
                                CompanionState::Idle
                            } else {
                                guard.state.companion
                            };
                            if next_state != guard.state.companion {
                                guard.state.companion = next_state;
                                push_pill(services.overlay.as_ref(), &guard.state, None, None).await;
                            }
                        }
                        Err(err) => {
                            let mut guard = ctx.lock().await;
                            if guard.state.companion != CompanionState::PausedPrivacy {
                                warn!(?err, "gnome-bridge D-Bus call failed; failing closed");
                            }
                            guard.state.on_bridge_disconnect();
                            push_pill(services.overlay.as_ref(), &guard.state, None, None).await;
                        }
                    }
                }
            }
            Some(ev) = vad_rx.recv() => {
                match ev {
                    VadEvent::Start { .. } => {
                        let mut guard = ctx.lock().await;
                        if guard.state.companion == CompanionState::PausedPrivacy {
                            continue;
                        }
                        guard.state.companion = CompanionState::Listening;
                        push_pill(services.overlay.as_ref(), &guard.state, None, None).await;
                    }
                    VadEvent::End { samples } => {
                        {
                            let mut guard = ctx.lock().await;
                            if guard.state.companion == CompanionState::PausedPrivacy {
                                continue;
                            }
                            guard.state.companion = CompanionState::Thinking;
                            push_pill(services.overlay.as_ref(), &guard.state, None, None).await;
                        }
                        let ctx_clone = Arc::clone(&ctx);
                        let svc_clone = Arc::clone(&services);
                        tokio::spawn(async move {
                            handle_voice_turn(samples, ctx_clone, svc_clone).await;
                        });
                    }
                    VadEvent::Energy(_) => {}
                }
            }
        }
    }

    let mut guard = ctx.lock().await;
    guard.state.trigger_abort();
    guard.state.companion = CompanionState::Idle;
    push_pill(services.overlay.as_ref(), &guard.state, None, None).await;
    info!("vaansen shutdown complete");
    Ok(())
}

async fn handle_voice_turn(
    samples: Vec<f32>,
    ctx: Arc<tokio::sync::Mutex<RuntimeCtx>>,
    svc: Arc<TurnServices>,
) {
    let transcript = match svc.stt.transcribe_16k(&samples).await {
        Ok(t) if !is_filler_fragment(&t) => t,
        Ok(_) => {
            let mut guard = ctx.lock().await;
            guard.state.companion = CompanionState::Idle;
            push_pill(svc.overlay.as_ref(), &guard.state, None, None).await;
            return;
        }
        Err(err) => {
            debug!(
                ?err,
                samples = samples.len(),
                "STT sidecar unavailable on 127.0.0.1:10300"
            );
            let mut guard = ctx.lock().await;
            guard.state.companion = CompanionState::Idle;
            push_pill(svc.overlay.as_ref(), &guard.state, None, None).await;
            return;
        }
    };

    info!(%transcript, "stt transcript");

    if let Some(action) = match_fast_path(&transcript) {
        match action {
            FastPathAction::Abort => {
                let mut guard = ctx.lock().await;
                guard.state.trigger_abort();
                push_pill(svc.overlay.as_ref(), &guard.state, Some(transcript), None).await;
            }
            FastPathAction::Pause => {
                let mut guard = ctx.lock().await;
                guard.state.companion = CompanionState::PausedPrivacy;
                push_pill(svc.overlay.as_ref(), &guard.state, Some(transcript), None).await;
            }
            FastPathAction::ToggleLocalOnly => {
                let mut guard = ctx.lock().await;
                guard.state.local_only = !guard.state.local_only;
                push_pill(svc.overlay.as_ref(), &guard.state, Some(transcript), None).await;
            }
            FastPathAction::SetMode(m) => {
                let mut guard = ctx.lock().await;
                guard.state.mode = m;
                push_pill(svc.overlay.as_ref(), &guard.state, Some(transcript), None).await;
            }
            FastPathAction::Intent(intent) => {
                let mut guard = ctx.lock().await;
                let verdict = svc.policy.evaluate(
                    guard.state.mode,
                    &guard.current_window,
                    &svc.default_bounds,
                    &intent,
                );
                let expected_wm = guard.current_window.wm_class.clone();
                let mut dctx = DispatchContext {
                    overlay: svc.overlay.as_ref(),
                    portal: &mut guard.portal_input,
                    token_store: &svc.rd_token_store,
                    bridge: svc.bridge.as_ref(),
                    expected_wm_class: &expected_wm,
                    latest_frame: &svc.latest_frame,
                };
                execute_validated_intent(&intent, &verdict, &mut dctx).await;
                let _ = svc
                    .journal
                    .record(AuditRecord {
                        timestamp_ms: i64::try_from(now_ms()).unwrap_or(0),
                        wm_class: expected_wm,
                        action_kind: "fast_path".to_owned(),
                        verdict: format!("{verdict:?}"),
                        metrics: LatencyMetrics::default(),
                    })
                    .await;
                push_pill(svc.overlay.as_ref(), &guard.state, Some(transcript), None).await;
            }
            FastPathAction::Plan(steps) => {
                const MAX_PLAN_STEPS: usize = 8;
                let mut searched_youtube_query: Option<String> = None;
                // If the plan starts with Ctrl+L (no OpenApp) and the active window isn't a browser,
                // open microsoft-edge first instead of typing a URL into the terminal.
                let mut steps = steps;
                if !matches!(steps.first(), Some(ActionIntent::OpenApp { .. })) {
                    let wm = ctx
                        .lock()
                        .await
                        .current_window
                        .wm_class
                        .to_ascii_lowercase();
                    if !wm.contains("edge") && !wm.contains("chrome") && !wm.contains("firefox") {
                        steps.insert(
                            0,
                            ActionIntent::OpenApp {
                                app_id: "microsoft-edge".to_owned(),
                            },
                        );
                    }
                }
                for (idx, step) in steps.into_iter().take(MAX_PLAN_STEPS).enumerate() {
                    {
                        let mut guard = ctx.lock().await;
                        if guard.state.cancellation_token().is_cancelled()
                            || guard.state.companion == CompanionState::PausedPrivacy
                        {
                            break;
                        }
                        if let ActionIntent::TypeText { ref text, .. } = step
                            && let Some((_, q)) =
                                text.split_once("youtube.com/results?search_query=")
                        {
                            searched_youtube_query = Some(q.replace('+', " "));
                        }
                        let verdict = svc.policy.evaluate(
                            guard.state.mode,
                            &guard.current_window,
                            &svc.default_bounds,
                            &step,
                        );
                        info!(
                            step = idx + 1,
                            ?step,
                            ?verdict,
                            "executing fast-path plan step"
                        );
                        let expected_wm = guard.current_window.wm_class.clone();
                        let mut dctx = DispatchContext {
                            overlay: svc.overlay.as_ref(),
                            portal: &mut guard.portal_input,
                            token_store: &svc.rd_token_store,
                            bridge: svc.bridge.as_ref(),
                            expected_wm_class: &expected_wm,
                            latest_frame: &svc.latest_frame,
                        };
                        execute_validated_intent(&step, &verdict, &mut dctx).await;
                    }
                    match step {
                        ActionIntent::OpenApp { .. } => {
                            tokio::time::sleep(Duration::from_millis(1200)).await;
                            if let Some(ref br) = svc.bridge
                                && let Ok(win) = br.get_focused_window(now_ms()).await
                            {
                                ctx.lock().await.current_window = win;
                            }
                        }
                        ActionIntent::KeyChord { .. } => {
                            tokio::time::sleep(Duration::from_millis(250)).await;
                        }
                        ActionIntent::TypeText { .. } => {
                            tokio::time::sleep(Duration::from_millis(150)).await;
                        }
                        _ => {}
                    }
                }
                if let Some(query) = searched_youtube_query {
                    tokio::time::sleep(Duration::from_millis(2500)).await;
                    let (wm_class, ocr_snapshot, mon_geom) = {
                        let mut guard = ctx.lock().await;
                        if guard.state.cancellation_token().is_cancelled()
                            || guard.state.companion == CompanionState::PausedPrivacy
                        {
                            guard.state.companion = CompanionState::Idle;
                            push_pill(svc.overlay.as_ref(), &guard.state, None, None).await;
                            return;
                        }
                        guard.last_ocr_frame_hash = None;
                        if svc.use_ocr {
                            let RuntimeCtx {
                                ocr_cache,
                                last_ocr_frame_hash,
                                current_window,
                                monitor_geom,
                                ..
                            } = &mut *guard;
                            refresh_ocr_cache(
                                &svc.latest_frame,
                                &svc.ocr,
                                ocr_cache,
                                last_ocr_frame_hash,
                                current_window,
                                monitor_geom,
                            )
                            .await;
                        }
                        (
                            guard.current_window.wm_class.clone(),
                            guard.ocr_cache.clone(),
                            guard.monitor_geom,
                        )
                    };
                    let yt_atspi = query_focused_atspi_elements(&wm_class, 35).await;
                    let yt_elements = build_ui_elements(&yt_atspi, &ocr_snapshot, &mon_geom);
                    if let Some(target) =
                        resolve_semantic_element_click(&format!("click {query}"), &yt_elements)
                    {
                        let mut guard = ctx.lock().await;
                        let click_intent = ActionIntent::Click {
                            target,
                            button: MouseButton::Left,
                            expected_frame_hash: guard.current_window.frame_hash,
                            expected_window_id: guard.current_window.window_id.clone(),
                        };
                        let verdict = svc.policy.evaluate(
                            guard.state.mode,
                            &guard.current_window,
                            &svc.default_bounds,
                            &click_intent,
                        );
                        info!(?click_intent, ?verdict, "auto-selecting YouTube result");
                        let expected_wm = guard.current_window.wm_class.clone();
                        let mut dctx = DispatchContext {
                            overlay: svc.overlay.as_ref(),
                            portal: &mut guard.portal_input,
                            token_store: &svc.rd_token_store,
                            bridge: svc.bridge.as_ref(),
                            expected_wm_class: &expected_wm,
                            latest_frame: &svc.latest_frame,
                        };
                        execute_validated_intent(&click_intent, &verdict, &mut dctx).await;
                    }
                }
                let guard = ctx.lock().await;
                let _ = svc
                    .journal
                    .record(AuditRecord {
                        timestamp_ms: i64::try_from(now_ms()).unwrap_or(0),
                        wm_class: guard.current_window.wm_class.clone(),
                        action_kind: "fast_path_plan".to_owned(),
                        verdict: "Allow".to_owned(),
                        metrics: LatencyMetrics::default(),
                    })
                    .await;
                push_pill(svc.overlay.as_ref(), &guard.state, Some(transcript), None).await;
            }
            FastPathAction::VolumeDelta(_) | FastPathAction::ToggleMute => {}
        }
        let mut guard = ctx.lock().await;
        if guard.state.companion != CompanionState::PausedPrivacy {
            guard.state.companion = CompanionState::Idle;
        }
        push_pill(svc.overlay.as_ref(), &guard.state, None, None).await;
        return;
    }

    let (win_snap, mon_geom) = {
        let mut guard = ctx.lock().await;
        if svc.use_ocr {
            let RuntimeCtx {
                ocr_cache,
                last_ocr_frame_hash,
                current_window,
                monitor_geom,
                ..
            } = &mut *guard;
            refresh_ocr_cache(
                &svc.latest_frame,
                &svc.ocr,
                ocr_cache,
                last_ocr_frame_hash,
                current_window,
                monitor_geom,
            )
            .await;
        } else if let Some(frame) = svc.latest_frame.snapshot() {
            guard.current_window.frame_hash = Some(frame.diff.frame_hash);
            guard.monitor_geom.physical_width = frame.width;
            guard.monitor_geom.physical_height = frame.height;
        }
        (guard.current_window.clone(), guard.monitor_geom)
    };

    let atspi_elements = query_focused_atspi_elements(&win_snap.wm_class, 35).await;
    if atspi_elements.is_empty() && !svc.use_ocr {
        let mut guard = ctx.lock().await;
        let RuntimeCtx {
            ocr_cache,
            last_ocr_frame_hash,
            current_window,
            monitor_geom,
            ..
        } = &mut *guard;
        refresh_ocr_cache(
            &svc.latest_frame,
            &svc.ocr,
            ocr_cache,
            last_ocr_frame_hash,
            current_window,
            monitor_geom,
        )
        .await;
    }
    let ocr_snapshot = ctx.lock().await.ocr_cache.clone();
    let ui_elements = build_ui_elements(&atspi_elements, &ocr_snapshot, &mon_geom);

    if let Some(target) = resolve_semantic_element_click(&transcript, &ui_elements) {
        let mut guard = ctx.lock().await;
        let intent = ActionIntent::Click {
            target,
            button: MouseButton::Left,
            expected_frame_hash: guard.current_window.frame_hash,
            expected_window_id: guard.current_window.window_id.clone(),
        };
        let verdict = svc.policy.evaluate(
            guard.state.mode,
            &guard.current_window,
            &svc.default_bounds,
            &intent,
        );
        info!(?intent, ?verdict, "semantic element click");
        let expected_wm = guard.current_window.wm_class.clone();
        let mut dctx = DispatchContext {
            overlay: svc.overlay.as_ref(),
            portal: &mut guard.portal_input,
            token_store: &svc.rd_token_store,
            bridge: svc.bridge.as_ref(),
            expected_wm_class: &expected_wm,
            latest_frame: &svc.latest_frame,
        };
        execute_validated_intent(&intent, &verdict, &mut dctx).await;
        push_pill(svc.overlay.as_ref(), &guard.state, Some(transcript), None).await;
    } else if is_click_request(&transcript) {
        warn!(%transcript, elements = ui_elements.len(), "no matching UI element found on screen");
        let guard = ctx.lock().await;
        push_pill(
            svc.overlay.as_ref(),
            &guard.state,
            Some("No matching target on screen".to_owned()),
            None,
        )
        .await;
    } else if !is_actionable_utterance(&transcript) {
        debug!(%transcript, "ignoring non-actionable ambient utterance");
    } else {
        let ui_context = format_ui_elements_context(&ui_elements);
        let attach_vision = needs_visual_context(&transcript, ui_elements.is_empty());
        let som_boxes: Vec<(usize, LogicalRect)> =
            ui_elements.iter().map(|el| (el.id, el.rect)).collect();
        let screen_bmp_b64 = if attach_vision && let Some(frame) = svc.latest_frame.snapshot() {
            tokio::task::spawn_blocking(move || {
                encode_downscaled_som_bmp_base64(&frame, 800, &som_boxes)
            })
            .await
            .ok()
            .flatten()
        } else {
            None
        };
        info!(
            ui_elements = ui_elements.len(),
            has_vision = screen_bmp_b64.is_some(),
            "dispatching LLM turn"
        );
        let (tx, mut rx) = mpsc::channel(32);
        let req = LlmRequest {
            model: "qwen3.5:2b".to_owned(),
            messages: vec![
                ChatMessage::text(
                    "system",
                    format!(
                        "You are Vaansen on Ubuntu GNOME Wayland (active window: {} - {}).\n\
                        Numbered #1, #2... yellow boxes on the screenshot match the element list below.\n\
                        Reply with ONLY one JSON object:\n\
                        - {{\"kind\":\"reply\",\"text\":\"...\"}} (if unclear/misheard/question)\n\
                        - {{\"kind\":\"click_element\",\"id\":N}} (click numbered element #N)\n\
                        - {{\"kind\":\"open_app\",\"app_id\":\"google-chrome\"}}\n\
                        - {{\"kind\":\"key_chord\",\"modifiers\":[\"ctrl\"],\"key\":\"t\"}}\n\
                        - {{\"kind\":\"scroll\",\"delta_x\":0,\"delta_y\":-5}}\n\
                        - {{\"kind\":\"type_text\",\"text\":\"...\",\"sensitive\":false}} (ONLY if user explicitly says 'type')\n\
                        NEVER guess open_app or key_chord if unclear; use reply.\n{}",
                        win_snap.wm_class, win_snap.title, ui_context
                    ),
                ),
                ChatMessage::with_image_bmp("user", transcript.clone(), screen_bmp_b64),
            ],
            temperature: 0.2,
            max_tokens: 96,
            json_schema: Some(llm_action_json_schema()),
        };
        if svc.llm.chat_stream(req, tx).await.is_ok() {
            let mut reply = String::new();
            while let Some(chunk) = rx.recv().await {
                match chunk {
                    LlmStreamChunk::Delta(d) => reply.push_str(&d),
                    LlmStreamChunk::Done => break,
                }
            }
            info!(%reply, "vaansen reply");
            let mut agent_caption = Some(reply.clone());
            let mut guard = ctx.lock().await;
            if let Ok((intent, verdict)) = validate_llm_action_with_elements(
                reply.trim(),
                &ui_elements,
                &svc.policy,
                guard.state.mode,
                &guard.current_window,
                &svc.default_bounds,
            ) {
                if matches!(intent, ActionIntent::TypeText { .. })
                    && !transcript.to_ascii_lowercase().contains("type")
                    && !transcript.to_ascii_lowercase().contains("write")
                {
                    warn!(%transcript, "dropped unrequested TypeText from LLM");
                } else if let ActionIntent::Reply { ref text } = intent {
                    agent_caption = Some(text.clone());
                    let spoken = text.clone();
                    let speaking_flag = Arc::clone(&svc.agent_speaking);
                    tokio::spawn(async move {
                        speaking_flag.store(true, Ordering::Release);
                        let _ = tokio::process::Command::new("spd-say")
                            .args(["--wait", &spoken])
                            .status()
                            .await;
                        speaking_flag.store(false, Ordering::Release);
                    });
                } else {
                    info!(?intent, ?verdict, "validated LLM action");
                    let expected_wm = guard.current_window.wm_class.clone();
                    let mut dctx = DispatchContext {
                        overlay: svc.overlay.as_ref(),
                        portal: &mut guard.portal_input,
                        token_store: &svc.rd_token_store,
                        bridge: svc.bridge.as_ref(),
                        expected_wm_class: &expected_wm,
                        latest_frame: &svc.latest_frame,
                    };
                    execute_validated_intent(&intent, &verdict, &mut dctx).await;
                }
            } else {
                debug!("non-JSON reply");
            }
            push_pill(
                svc.overlay.as_ref(),
                &guard.state,
                Some(transcript),
                agent_caption,
            )
            .await;
        } else {
            debug!("llama-server not running on 127.0.0.1:8080");
        }
    }

    let mut guard = ctx.lock().await;
    if guard.state.companion != CompanionState::PausedPrivacy {
        guard.state.companion = CompanionState::Idle;
    }
    push_pill(svc.overlay.as_ref(), &guard.state, None, None).await;
}

async fn refresh_ocr_cache(
    latest_frame: &LatestFrameBuffer,
    ocr: &LoopbackOcrClient,
    ocr_cache: &mut Vec<OcrLine>,
    last_ocr_frame_hash: &mut Option<u64>,
    current_window: &mut WindowContext,
    monitor_geom: &mut MonitorGeometry,
) {
    let Some(frame) = latest_frame.snapshot() else {
        return;
    };
    if *last_ocr_frame_hash == Some(frame.diff.frame_hash) {
        return;
    }
    *last_ocr_frame_hash = Some(frame.diff.frame_hash);
    current_window.frame_hash = Some(frame.diff.frame_hash);
    monitor_geom.physical_width = frame.width;
    monitor_geom.physical_height = frame.height;
    let Some(crop) = crop_dirty_region(&frame) else {
        return;
    };
    let region = crop.region;
    let req = CroppedOcrRequest {
        region,
        width: region.width,
        height: region.height,
        rgba_crop: crop.rgba,
    };
    if let Ok(lines) = ocr.recognize_crop(req).await {
        ocr_cache.retain(|old| {
            let cx = old.x.saturating_add(old.width / 2);
            let cy = old.y.saturating_add(old.height / 2);
            !(cx >= region.x
                && cx < region.x.saturating_add(region.width)
                && cy >= region.y
                && cy < region.y.saturating_add(region.height))
        });
        ocr_cache.extend(lines);
        if ocr_cache.len() > 60 {
            let drop_n = ocr_cache.len() - 60;
            ocr_cache.drain(..drop_n);
        }
    }
}
