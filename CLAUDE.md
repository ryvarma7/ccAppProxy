# CLAUDE.md — ccAppProxy

Project guidance for Claude Code (and any agent) working in this repository.

## What this is

ccAppProxy is a Windows desktop app (Tauri 2 + React 19 + TypeScript + Rust) with one page and one ON/OFF toggle. Turning it ON starts a local loopback proxy on `127.0.0.1:15721` and points Claude Desktop at it:

- **Claude Desktop** (Code tab) — via its official 3P gateway mode (`%LOCALAPPDATA%\Claude-3p\claude_desktop_config.json`). The Desktop app otherwise injects `ANTHROPIC_BASE_URL=https://api.anthropic.com` and ignores `~/.claude/settings.json`.

Claude Desktop then talks to Hugging Face (`https://router.huggingface.co`) or any configured provider with model mapping. Turning it OFF stops the proxy and restores Claude Desktop's config file byte-exact from backup. Provider API keys live in Windows Credential Manager, never in JSON or logs. The app is fully offline: no telemetry, no update checks, no CDN, no remote fonts.

## Repository layout

```
src/                       React frontend (one page)
  App.tsx                  state, wires everything, banners
  api.ts                   typed invoke/listen wrappers — command arg keys are camelCase
  theme.ts                 data-theme / data-density / data-accent on <html>
  components/              Toggle, Dashboard, ProviderPanel, HowTo (in-app Claude Desktop tutorial), Onboarding, Sidebar, Settings
  styles.css               Fluent/Win11 CSS variables, light/dark via media query + data-theme, accent/density variants, Segoe UI Variable
src-tauri/
  src/
    lib.rs                 Tauri setup: plugins, engine init, recover, tray, invoke_handler, close-to-tray
    main.rs                binary entry -> ccappproxy_lib::run()
    engine.rs              Engine state machine: toggle_on / toggle_off, transactional apply/restore, op mutex, status watcher, metrics
    commands.rs            Tauri commands (all frontend-facing API); restart_client closes packaged MSIX processes only and relaunches by exact AUMID
    tray.rs                tray menu (Open / Toggle / Quit), error events, restore-before-exit
    config.rs              AppConfig, Profile, Theme, Density, Accent, load/save at %APPDATA%\ccAppProxy\config.json
    models.rs              ModelMapping, Tier, map_model
    secrets.rs             SecretStore: Windows Credential Manager (service CcAppProxy, target CcAppProxy:<profile_id>) or in-memory for tests
    journal.rs             crash journal <config_dir>/journal/journal.json (append before mutation, clear after restore)
    error.rs               AppError { Config, Io, Secret, Proxy, Upstream }
    clients/               config writers
      mod.rs               ClientConfig trait, ConnectCtx, ChangeRecord, recover_on_startup, backup_dir_for, roots
      claude_desktop.rs    merges inferenceProvider/inferenceGateway* keys, backup/restore
    proxy/
      mod.rs               Dialect, map_error_status, redact (token-boundary aware)
      server.rs            axum router, auth (constant-time bearer/x-api-key), loopback Host guard, handlers, metrics
      passthrough.rs       passthrough + translated streaming, terminal-event synthesis, retry (connect only), error mapping
      sse.rs               incremental SSE parse/format
      translate_anthropic.rs  Anthropic <-> OpenAI Chat request/response/stream translation
      models.rs            /v1/models, /claude-desktop/v1/models catalog response (Claude route advertises the selected Claude model)
      log.rs               redacted request log -> logs/proxy.log (1 MB rotation)
  tests/                   integration tests (see "Tests" below)
scripts/build-portable.ps1 portable zip builder
docs/why_claude_code_windows_app_blocks_hugging_face_api.md  background report
```

## Commands

```bash
# Frontend
npm test                  # vitest (27 tests)
npm run build             # tsc && vite build -> dist/

# Rust (prepend ~/.cargo/bin to PATH on this machine)
cd src-tauri && cargo test
cd src-tauri && cargo check

# Dev / build
npm run tauri dev         # dev window (blocks)
npm run tauri build       # release + NSIS installer -> src-tauri/target/release/bundle/nsis/ccAppProxy_0.2.0_x64-setup.exe
pwsh scripts/build-portable.ps1 -Version 0.2.0   # -> dist-portable/ccAppProxy_0.2.0_portable.zip
```

CI: `.github/workflows/release.yml` runs on tag `v*`, Node 22 (vitest 5 / jsdom 31 need Node >=22.12), Rust stable MSVC, `SKIP_CRED_TESTS=1` for `cargo test`, builds NSIS + portable zip + SHA256SUMS, publishes GitHub Release.

## Non-negotiable constraints

- Listen `127.0.0.1` only. Never `0.0.0.0`. Non-loopback `Host` returns 403.
- Every proxy route except `/health` requires the stable local bearer token (`Authorization: Bearer` or `x-api-key`). The token is generated once, persisted in `config.json` (`proxy_token`), reused across toggles, and shown in the UI (`Status.token`). Never rotate it per start: Claude Desktop seals its copy in `configLibrary`, so rotation forces a manual re-paste. Compare exact bytes, constant time. Only the `Bearer` scheme is case-insensitive.
- Never log `Authorization`, `x-api-key`, `cookie`, or request/response bodies. Log lines contain method, route, models, status, latency only.
- Provider keys go in Windows Credential Manager (`SecretStore`) only — never JSON, config files, logs, or error messages. Error mapping redacts `Bearer ...`, `sk-...`, `hf_...` at token boundaries.
- Model IDs with `:` suffixes (e.g. `deepseek-ai/DeepSeek-V4.1-Flash:cheapest`) must be preserved verbatim.
- Streaming: forward incrementally, flush per event. Truncated upstream stream emits a terminal event (`message_stop` / `response.completed`); never double-emit terminal events; Anthropic `event: error` is terminal. Translated streams: detect upstream error payloads and emit an inbound-dialect error frame instead of a success terminal.
- Retry only connect errors before first byte (max 2, 250 ms backoff). Connect timeout 15 s, stream idle 300 s.
- OFF never kills Claude Desktop; restores config and shows a restart hint banner.
- Restore must be byte-exact from backup. Journal record appended before any mutation; a failed restore keeps the journal record; rollback removes it only after restore succeeds.
- Fully offline app: no telemetry, no update checks, no CDN, no web fonts. Strict CSP in `tauri.conf.json`.
- Unsigned per-user NSIS installer; MIT license; English UI; Conventional Commits; **no Claude Code attribution / no `Co-Authored-By` line in commits**. Push directly to `main` (`origin` = https://github.com/ryvarma7/ccAppProxy.git).

## Frontend/backend contract (easy to break)

- Tauri 2 defaults command argument keys to **camelCase**. `src/api.ts` sends `{ profileId }` for `fetch_models`/`test_provider`; Rust params are `profile_id`. Keep all invoke arg keys camelCase.
- Commands (exact): `get_config`, `save_profile({profile, key})`, `delete_profile({id})`, `set_active_profile({id})`, `fetch_models({profileId})`, `test_provider({profileId})`, `toggle({power})`, `get_status`, `restart_client()`, `open_logs`, `set_theme({theme})`, `set_density({density})`, `set_accent({accent})`, `set_tray_close_to_tray({enabled})`, `set_autostart({enabled})`, `get_version`, `get_recovery_error`, `complete_onboarding({remember})`, `set_selected_model({model})`, `set_proxy_token({token})`, `has_key({profileId})`, `get_app_models`.
- `Status` includes `token`; the UI shows it under **Connection details** with a Copy button and the **How to configure** guide.
- Toggle ON passes `{ power: true }`; toggle OFF passes `{ power: false }`.
- Events from backend: `status-changed` (debounced metric updates, tray toggle), `error` (string payload for banner).
- Profile edit while proxy running only takes effect after OFF/ON (UI shows hint). Proxy captures profile at start.
- Model mapping used by proxy: `claude-*haiku*` → `background` if set, else `main`; everything else → `main`. `subagent` is reserved and not used in routing (UI shows it, docs say so).

## Paths the app touches (real machine)

- Config + journal: `%APPDATA%\ccAppProxy\config.json`, `%APPDATA%\ccAppProxy\journal\journal.json`
- Logs: `%APPDATA%\ccAppProxy\logs\proxy.log`
- Claude Desktop: `%LOCALAPPDATA%\Claude-3p\claude_desktop_config.json`; backups in `<parent>\ccappproxy-backups\`
- Credential Manager: service `CcAppProxy`, username `<profile_id>`, target `CcAppProxy:<profile_id>`
- Never touch `~/.claude/settings.json` or `~/.claude/huggingface.json`.

## Tests

- Rust integration tests in `src-tauri/tests/`: `models_test`, `config_test`, `secrets_test`, `sse_test`, `translate_test`, `proxy_test`, `clients_test`, `engine_test`; fixtures in `src-tauri/tests/fixtures/`; mock upstream in `tests/support/mod.rs`.
- `secrets_test::real_credential_manager_roundtrip` touches real Credential Manager; skip via env `SKIP_CRED_TESTS=1` (CI sets it).
- Frontend tests in `src/App.test.tsx` mock `@tauri-apps/api/core` `invoke` and `@tauri-apps/api/event` `listen`; they assert exact invoke arg shapes.
- Test output must be pristine (no warnings).

## Known caveats / open items

- Live E2E not automated: installer launch, Claude Desktop 3P gateway, real HF streaming, idle RAM < 30 MB all need a real machine with the apps.
- Claude Desktop 3P config quirk: `configLibrary` secondary copy is not written; writes only `claude_desktop_config.json`.
- Claude Desktop discovery drops non-Claude model IDs, so `/claude-desktop/v1/models` advertises the selected Claude model from the picker catalog (proxy maps it to Main). The setup guide still recommends Model discovery OFF.
- Claude Desktop stores gateway creds sealed in `%LOCALAPPDATA%\Claude-3p\configLibrary\<id>.json` after the user saves the dialog; ccAppProxy only writes `claude_desktop_config.json` and cannot update the sealed copy. Stable token avoids repeated re-paste.
- `restart_client`: `taskkill /IM Claude.exe` is unsafe (matches `%USERPROFILE%\.local\bin\claude.exe` and Claude-3p's bundled CLI). Current implementation filters `Win32_Process` by `ExecutablePath` containing `\windowsapps\claude_`, then launches via `explorer.exe shell:AppsFolder\<AUMID>` (`Claude_pzs8sxrjxfjjc!Claude`). Bare `shell:AppsFolder\Claude` opens Documents instead of the app.
- App version is 0.2.0.
- `map_model` only handles main/background; subagent field unused.
- Logs record `tokens_used=0` (usage not parsed in log path).
- Recovery error is one-shot via `get_recovery_error`; React StrictMode dev double-effect may consume it early.
- `redact` is boundary-checked but prefix-based (`sk-`, `hf_`, `Bearer`); a provider key without those prefixes is not auto-redacted from upstream error text beyond key-shape heuristics.
- NSIS tooling download can time out on slow networks; build-agent pre-seeded `%LOCALAPPDATA%\tauri\` cache. Fresh CI runner worked.
- Portable zip entries are flat (`ccappproxy.exe`, `LICENSE`, `README.md`) at archive root.
