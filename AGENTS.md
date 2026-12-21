# AGENTS.md — Engineering Governance Charter (`vaansen`)

1. **Workflow:** ALWAYS follow Plan -> Minimal Incremental Diff -> Verify (`cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test`). Never rewrite whole files when a targeted diff suffices.
2. **Search-Before-Read:** Search symbols via `rust-analyzer-mcp` or `rg` before opening files >250 lines.
3. **Halt Rule:** After TWO identical compile/runtime/test errors, STOP immediately, dump exact stderr + hypothesis, and ask before retrying.
4. **Safety Boundary:** ALL permission checks, blocklists, coordinate bounds, mode gates, and kill-switch logic MUST remain deterministic Rust code in `agent-safety`. Never delegate safety validation to an LLM prompt.
5. **No Blocking on Tokio:** Never run ONNX inference (Silero/sherpa-onnx/RapidOCR), WebP encoding, or SQLite writes directly on Tokio async worker threads — isolate to `tokio::task::spawn_blocking` or dedicated OS worker threads. Never hold a `std::sync::MutexGuard` across `.await`. Use bounded channels by default.
6. **Rust Discipline (Edition 2024, MSRV 1.93+):**
   - Default to `#![forbid(unsafe_code)]` in crates that do not need FFI. Any `unsafe` block requires a `// SAFETY:` comment.
   - Make invalid states unrepresentable (enums over bool pairs); use newtypes for IDs and units.
   - Libraries use `thiserror` typed enums; binaries/apps use `anyhow` with `.context(...)`. No `unwrap()` on I/O, network, or lock results in production paths.
   - Accept borrowed (`&str`, `&[T]`, `&Path`), return owned. Keep items private (`pub(crate)` before `pub`).
   - Never silence warnings or delete tests to get a green build.
7. **No Hardcoded Secrets or Unsafe Perms:** Default runtime MUST operate 100% locally with zero API keys or external HTTP calls. If optional cloud TTS is enabled, API keys must use the `keyring` crate. Never emit `chmod 666`, never disable TLS verification, and never log raw keystrokes or screen buffers.
8. **Dependency & Verification Discipline:** Justify every new crate (MIT/Apache-2.0/BSD, MSRV <= 1.93, no Electron/WebView) and verify with `cargo deny check`. Every PR/commit touching latency paths must report delta against `agent-bench`.
