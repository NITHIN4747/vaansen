# vaansen

100% local-first, open-source, Linux/Wayland-first desktop control agent written in Rust.

## Architecture
- `crates/agent-types`: Shared DTOs, `AgentMode` (`Guide` default, `DryRun`, `Drive`, `Background`), `CompanionState`, `ActionIntent`, `SafetyVerdict`.
- `crates/agent-safety`: Deterministic policy engine (window/title blocklists, coordinate bounds, stale `frame_hash` & `window_id` guards, double-`Esc` & pointer-delta kill-switch).
- `crates/agent-core`: State machine, `CancellationToken` abort, `ModifierGuard`, SQLite WAL audit journal, and `ResidencyManager` (`<= 8,192 MB` AI-weight cap + `/proc/meminfo` & ACPI `platform_profile`).
- `crates/agent-audio`: PipeWire 16 kHz capture (`ec_source`) + `silero` 0.7.0 VAD + `<15 ms` barge-in.
- `crates/agent-vision`: `ashpd` ScreenCast + `0600` `restore_token`, 64×64 `xxh3` tile diff, HiDPI fractional coordinate transform, and `org.vaansen.Bridge` D-Bus client.
- `crates/agent-input`: `ashpd` RemoteDesktop + `NotifyKeyboardKeysym` backend (GNOME 50 Wayland-native).
- `crates/agent-overlay-ipc` & `crates/agent-overlay-wlroots`: Overlay IPC + wlroots surface state.
- `crates/agent-providers` & `crates/agent-router`: `llama-server` Vulkan (`-fa off`), Ollama (`keep_alive: 0` unload), `sherpa-onnx` / Wyoming STT/TTS, dirty-crop OCR, Tier 1 fast-path, and `<untrusted_screen_ocr>` prompt guard.
- `crates/agent-bench`: Automated verification & latency benchmark suite.
- `gnome-extension/`: Bundled GNOME Shell 48–50 extension (`org.vaansen.Bridge` + click-through pill, spotlight, flying reticle, step callouts, Tamil-capable caption bar, and approval card).

## Quick Start (Ubuntu 26.04.1 LTS)
```bash
./scripts/setup-ubuntu-26.04.sh
./gnome-extension/install.sh
./scripts/run-llama-vulkan.sh   # optional local Vulkan server on 127.0.0.1:8080
```

## Verification (Wi-Fi OFF)
```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace --offline
cargo run --release -p agent-bench --offline
cargo deny --offline check
```

## License
MIT — see [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
